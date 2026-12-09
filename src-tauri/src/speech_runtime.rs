//! Bounded native microphone capture and in-process speech worker.

use crate::contracts;
use crate::ipc::IpcError;
use crate::speech::{
    CopySpeechHistoryTranscriptRequest, SpeechController, SpeechHistoryEntry, SpeechSessionNonce,
    SpeechStatusEvent, SpeechStatusKind, SpeechVoiceLevelEvent, StartSpeechCaptureRequest,
    StartSpeechCaptureResponse, StopSpeechCaptureRequest, MAX_RECORDING_DURATION,
    MAX_SPEECH_HISTORY_ENTRIES, MAX_SPEECH_HISTORY_TRANSCRIPT_BYTES,
};
use crate::speech_model_pool::{
    AcquireError, AcquireWait, FailureKind, IdleStep, Lease, LoadDecision, LoadTicket, ModelPool,
    PoolState, Retired, SystemClock,
};
use crate::speech_streaming::{
    merge_tdt_window, BoundedIntake, InputCloseReason, IntakeResult, WorkerMessage,
    FINALIZATION_TIMEOUT, OVERLAP_SEGMENTS, SEGMENT_SAMPLES, WINDOW_SEGMENTS,
};
use crate::sync_ext::LockExt;
use crate::voice_command::{
    route_transcript, SpeechIntent, Transcript, TranscriptSinks, VoiceCommandMachine,
    VoiceFeedback, VoiceState,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parakeet_rs::Transcriber;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const TARGET_RATE: u32 = 16_000;
const MODEL_RESOURCE: &str = "resources/speech-models/parakeet-tdt-0.6b-v2-int8";
const GENERIC_ERROR: &str = "Speech operation failed";
const TERMINAL_RESET_DELAY: Duration = Duration::from_millis(1500);
const MIN_CAPTURE_SAMPLES: usize = 1_600;
/// Fallback only: every session unloads the model when it ends (`unload_after_session`), so this
/// timer covers a missed or refused session-end unload. Not zero: the idle task would otherwise
/// unload a freshly loaded model before the worker acquires it and cause a reload loop.
const MODEL_IDLE_UNLOAD: Duration = Duration::from_secs(60);
/// While the model loads, the worker drains captured audio at least this often.
const MODEL_POLL_SLICE: Duration = Duration::from_millis(25);
/// Pre-model audio cap: a full recording plus the bounded tail segments.
const MAX_BUFFERED_SAMPLES: usize =
    MAX_RECORDING_DURATION.as_secs() as usize * TARGET_RATE as usize + 2 * SEGMENT_SAMPLES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SpeechFailure {
    CaptureStreamError,
    CaptureCallbackLoss,
    CaptureEmpty,
    CaptureShort,
    ModelLoadFailed,
    AsrInputInvalid,
    AsrFailed,
    TranscriptEmpty,
    Clipboard(crate::speech_clipboard::ClipboardFailure),
    Timeout,
    StateRace,
}

impl SpeechFailure {
    const fn code(self) -> &'static str {
        match self {
            Self::CaptureStreamError => "capture-stream-error",
            Self::CaptureCallbackLoss => "capture-callback-loss",
            Self::CaptureEmpty => "capture-empty",
            Self::CaptureShort => "capture-short",
            Self::ModelLoadFailed => "model-load-failed",
            Self::AsrInputInvalid => "asr-input-invalid",
            Self::AsrFailed => "asr-failed",
            Self::TranscriptEmpty => "transcript-empty",
            Self::Clipboard(failure) => failure.code(),
            Self::Timeout => "timeout",
            Self::StateRace => "state-race",
        }
    }
}

/// Decides how a finished transcript reaches the clipboard. No captured target: plain copy. A target that
/// `blocks` synthetic input (higher integrity or unreadable token): plain write with no exclusion formats and
/// no restore, then `TargetElevated` (`paste-target-elevated`), before any paste-back write. Otherwise `paste_back`.
fn publish_transcript<T: Copy>(
    text: &str,
    target: Option<T>,
    blocks: impl Fn(T) -> bool,
    write_plain: impl FnOnce(&str) -> Result<(), crate::speech_clipboard::ClipboardFailure>,
    paste_back: impl FnOnce(T) -> Result<(), crate::speech_clipboard::ClipboardFailure>,
) -> Result<(), crate::speech_clipboard::ClipboardFailure> {
    let Some(target) = target else {
        return write_plain(text);
    };
    if blocks(target) {
        write_plain(text)?;
        return Err(map_paste_failure(
            crate::speech_target::SpeechPasteFailure::TargetElevated,
        ));
    }
    paste_back(target)
}

/// How long the target gets to read the pasted transcript before the prior clipboard is restored.
const PASTE_RESTORE_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

fn map_paste_failure(
    failure: crate::speech_target::SpeechPasteFailure,
) -> crate::speech_clipboard::ClipboardFailure {
    use crate::speech_clipboard::ClipboardFailure;
    use crate::speech_target::SpeechPasteFailure;
    match failure {
        SpeechPasteFailure::TargetUnavailable => ClipboardFailure::PasteTargetUnavailable,
        SpeechPasteFailure::TargetChanged => ClipboardFailure::PasteTargetChanged,
        SpeechPasteFailure::FocusDenied => ClipboardFailure::PasteFocusDenied,
        SpeechPasteFailure::InputRejected => ClipboardFailure::PasteInputRejected,
        SpeechPasteFailure::TargetElevated => ClipboardFailure::PasteTargetElevated,
    }
}

#[derive(Default)]
struct CaptureHealth {
    stream_error: AtomicBool,
    callback_drops: AtomicU64,
}

struct Capture {
    stream: Stream,
    intake: Arc<BoundedIntake>,
    tail: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
    channels: u16,
    health: Arc<CaptureHealth>,
    meter: Arc<AtomicU32>,
}

/// Runs `work` under the gate native dictation delivery uses, so two key injections never interleave
/// and shutdown waits for it. `Err` when the shell is already shutting down.
pub(crate) fn run_under_delivery_gate<T>(
    app: &AppHandle,
    work: impl FnOnce() -> T,
) -> Result<T, ()> {
    let state = app.state::<SpeechRuntimeState>();
    let _delivery = state.delivery.lock().map_err(|_| ())?;
    if state.shutting_down.load(Ordering::Acquire) {
        return Err(());
    }
    Ok(work())
}

pub(crate) struct SpeechRuntimeState {
    workers: Arc<crate::shutdown_workers::WorkerGroup>,
    inner: Mutex<RuntimeInner>,
    generation: AtomicU64,
    commit: Mutex<()>,
    /// Orders native indicator actions without extending the lifecycle commit gate.
    visibility_order: Mutex<()>,
    /// Serializes cancellation with the native clipboard/focus/input delivery.
    /// It is never held with `inner` or `history` during the native operations.
    delivery: Mutex<()>,
    focus_admission: Mutex<FocusAdmission>,
    focus_drained: Condvar,
    shutting_down: AtomicBool,
    epoch: Instant,
    history: Mutex<VecDeque<SpeechHistoryEntry>>,
    /// Lazily loaded model; nothing is loaded until the first capture or import.
    model_pool: Arc<ModelPool<parakeet_rs::ParakeetTDT>>,
    /// Set once the single idle-unload task has been spawned.
    idle_task_started: AtomicBool,
    model_operation: Mutex<ModelOperation>,
    /// Bound once at startup: lifecycle transitions that happen where no window handle is at hand (the idle
    /// unload, an import's reservation) tell the `speech-model` feed through it.
    feed_app: OnceLock<AppHandle>,
}

#[derive(Default)]
struct FocusAdmission {
    closed: bool,
    in_flight: usize,
}

struct FocusLease<'a>(&'a SpeechRuntimeState);

impl Drop for FocusLease<'_> {
    fn drop(&mut self) {
        if let Ok(mut admission) = self.0.focus_admission.lock() {
            admission.in_flight -= 1;
            self.0.focus_drained.notify_all();
        }
    }
}

/// Import reservation and the last published model source/error. `epoch` is bumped by import
/// admission and exit so a late load never publishes stale details.
#[derive(Default)]
struct ModelOperation {
    importing: bool,
    epoch: u64,
    source: Option<&'static str>,
    error: Option<String>,
    /// Latest progress of the in-flight one-click download (`Some` exactly while one runs).
    download: Option<ModelDownload>,
    /// Cancel flag of the in-flight download, watched by the transfer.
    download_cancel: Option<Arc<AtomicBool>>,
}

/// Progress of the one-click model download, as published on the `speech-model` feed.
#[derive(Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelDownload {
    received_bytes: crate::ipc::wire::SafeU64,
    total_bytes: crate::ipc::wire::SafeU64,
    file: String,
}

#[derive(Clone, serde::Serialize, specta::Type)]
pub(crate) struct ModelStatus {
    state: &'static str,
    source: Option<&'static str>,
    error: Option<String>,
    download: Option<ModelDownload>,
}

#[derive(serde::Serialize, specta::Type)]
pub(crate) struct ImportModelResponse {
    cancelled: bool,
    model: ModelStatus,
}

struct RuntimeInner {
    controller: SpeechController,
    capture: Option<Capture>,
    paste_target: Option<SessionPasteTarget>,
    prepared: Option<PreparedPasteTarget>,
    next_reservation: u64,
    /// Voice command mode. It shares this lock with the controller so dictation and command mode exclude each
    /// other atomically (one capture at a time).
    voice: VoiceCommandMachine,
    /// What the latest session was started for; decides where its transcript goes.
    session_intent: SpeechIntent,
}

struct PreparedPasteTarget {
    reservation_id: u64,
    target: Option<crate::speech_target::SpeechPasteTarget>,
    prepared_at: Instant,
    /// Only the native side creates a command reservation; the renderer cannot switch a reservation's intent.
    intent: SpeechIntent,
}

struct SessionPasteTarget {
    nonce: SpeechSessionNonce,
    target: Option<crate::speech_target::SpeechPasteTarget>,
}

impl RuntimeInner {
    fn matches_prepared_request(&self, request: StartSpeechCaptureRequest) -> bool {
        self.prepared.as_ref().is_some_and(|prepared| {
            prepared.reservation_id == request.reservation_id
                && prepared.intent == request.intent
                && prepared.prepared_at.elapsed() < Duration::from_secs(2)
        })
    }

    /// Ends a voice command session that failed or was cancelled and tags the terminal event so the indicator
    /// can say what happened. A no-op for dictation.
    fn tag_command_failure(&mut self, event: &mut SpeechStatusEvent) {
        if self.session_intent != SpeechIntent::Command || event.status != SpeechStatusKind::Error {
            return;
        }
        let Some(nonce) = event.nonce else {
            return;
        };
        // A failed command ends as `commandDone` with its feedback, so the indicator shows it like any other
        // command outcome; dictation errors keep their error status. The voice machine is only failed when this
        // event really is the terminal state of the current session (a stale event must not end a newer one).
        if !self.controller.mark_command_done(nonce) {
            return;
        }
        self.voice.fail();
        let timed_out = event.error.as_deref() == Some(crate::speech::SPEECH_TIMEOUT_CODE);
        event.status = SpeechStatusKind::CommandDone;
        event.error = None;
        event.command = Some(if timed_out {
            VoiceFeedback::Timeout
        } else {
            VoiceFeedback::Error
        });
    }

    fn take_session_target(&mut self, nonce: SpeechSessionNonce) -> Option<SessionPasteTarget> {
        if self
            .paste_target
            .as_ref()
            .is_some_and(|slot| slot.nonce == nonce)
        {
            self.paste_target.take()
        } else {
            None
        }
    }
}

impl Default for SpeechRuntimeState {
    fn default() -> Self {
        Self {
            workers: Arc::new(crate::shutdown_workers::WorkerGroup::default()),
            inner: Mutex::new(RuntimeInner {
                controller: SpeechController::default(),
                capture: None,
                paste_target: None,
                prepared: None,
                next_reservation: 0,
                voice: VoiceCommandMachine::new(),
                session_intent: SpeechIntent::Dictation,
            }),
            generation: AtomicU64::new(0),
            commit: Mutex::new(()),
            visibility_order: Mutex::new(()),
            delivery: Mutex::new(()),
            focus_admission: Mutex::new(FocusAdmission::default()),
            focus_drained: Condvar::new(),
            shutting_down: AtomicBool::new(false),
            epoch: Instant::now(),
            history: Mutex::new(VecDeque::with_capacity(MAX_SPEECH_HISTORY_ENTRIES)),
            model_pool: ModelPool::new(Arc::new(SystemClock::new())),
            idle_task_started: AtomicBool::new(false),
            model_operation: Mutex::new(ModelOperation::default()),
            feed_app: OnceLock::new(),
        }
    }
}

impl SpeechRuntimeState {
    /// The model status changed (load started or finished, import began or ended, idle unload): the
    /// `speech-model` feed re-reads it. Non-blocking, safe under any lock; a no-op before `bind_feed`.
    fn notify_model(&self) {
        if let Some(app) = self.feed_app.get() {
            crate::state_feed::notify(app, crate::state_feed::StateTopic::SpeechModel);
        }
    }

    /// Asks the in-flight model download (if any) to stop. True only while a download is running.
    fn request_download_cancel(&self) -> bool {
        let Ok(operation) = self.model_operation.lock() else {
            return false;
        };
        match &operation.download_cancel {
            Some(cancel) => {
                cancel.store(true, Ordering::Release);
                true
            }
            None => false,
        }
    }

    /// Publishes download progress on the feed (callers throttle).
    fn report_download(&self, progress: &crate::speech_model_download::DownloadProgress) {
        // Exit is draining: no progress notifications may contend with its locks.
        if self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut operation) = self.model_operation.lock() {
            if operation.download.is_none() {
                return;
            }
            operation.download = Some(ModelDownload {
                received_bytes: crate::ipc::wire::SafeU64(progress.received_bytes),
                total_bytes: crate::ipc::wire::SafeU64(progress.total_bytes),
                file: progress.file.clone(),
            });
        }
        self.notify_model();
    }
}

/// Startup: lets the runtime tell the `speech-model` feed about transitions it cannot attribute to a window.
pub(crate) fn bind_feed(app: &AppHandle) {
    let _ = app.state::<SpeechRuntimeState>().feed_app.set(app.clone());
}

fn bounded_transcript(text: &str) -> String {
    let mut end = text.len().min(MAX_SPEECH_HISTORY_TRANSCRIPT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
fn record_clipboard_attempt<F>(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    transcript: &str,
    publish: F,
) -> Result<(), crate::speech_clipboard::ClipboardFailure>
where
    F: FnOnce(&SpeechHistoryEntry) -> Result<(), crate::speech_clipboard::ClipboardFailure>,
{
    let inserted = insert_history_attempt(state, nonce, transcript)
        .map_err(|_| crate::speech_clipboard::ClipboardFailure::PublishRejected)?;
    let result = publish(&inserted);
    update_history_outcome(
        state,
        nonce,
        match result {
            Ok(()) => "copied",
            Err(failure) => failure.code(),
        },
    )
    .map_err(|_| crate::speech_clipboard::ClipboardFailure::PublishRejected)?;
    result
}

fn insert_history_attempt(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    transcript: &str,
) -> Result<SpeechHistoryEntry, ()> {
    let mut history = state.history.lock().map_err(|_| ())?;
    let entry = SpeechHistoryEntry {
        nonce,
        transcript: bounded_transcript(transcript),
        outcome: String::new(),
    };
    history.push_front(entry.clone());
    history.truncate(MAX_SPEECH_HISTORY_ENTRIES);
    Ok(entry)
}

fn update_history_outcome(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    outcome: &str,
) -> Result<(), ()> {
    let mut history = state.history.lock().map_err(|_| ())?;
    let entry = history
        .iter_mut()
        .find(|entry| entry.nonce == nonce)
        .ok_or(())?;
    entry.outcome = outcome.to_owned();
    Ok(())
}

/// The `speech-history` feed payload (newest first, at most five entries): read at send time, never cached in
/// the hub, and only the speech history panel is authorized for the topic.
pub(crate) fn history_feed_snapshot(app: &AppHandle) -> Result<Vec<SpeechHistoryEntry>, String> {
    let state = app.state::<SpeechRuntimeState>();
    state
        .history
        .lock()
        .map(|history| history.iter().cloned().collect())
        .map_err(|_| GENERIC_ERROR.to_owned())
}

fn copy_retained_history_transcript<F>(
    state: &SpeechRuntimeState,
    request: CopySpeechHistoryTranscriptRequest,
    publish: F,
) -> Result<(), String>
where
    F: FnOnce(&str) -> Result<(), crate::speech_clipboard::ClipboardFailure>,
{
    let transcript = {
        let history = state.history.lock().map_err(|_| GENERIC_ERROR.to_owned())?;
        let entry = history
            .iter()
            .find(|entry| entry.nonce == request.nonce)
            .ok_or_else(|| GENERIC_ERROR.to_owned())?;
        entry.transcript.clone()
    };
    publish(&transcript).map_err(|_| GENERIC_ERROR.to_owned())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn copy_speech_history_transcript(
    window: tauri::WebviewWindow,
    app: AppHandle,
    request: CopySpeechHistoryTranscriptRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "copy_speech_history_transcript")?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    let work = app.state::<SpeechRuntimeState>().workers.enter()?;
    (crate::ipc::blocking::run_blocking("copy_speech_history_transcript", move || {
        let (_admission, _work) = (admission, work);
        let state = app.state::<SpeechRuntimeState>();
        copy_retained_history_transcript(&state, request, |transcript| {
            crate::speech_clipboard::write_unicode_text(transcript)
        })
    })
    .await)
        .map_err(IpcError::from)
}

impl SpeechRuntimeState {
    fn admit_focus(&self, nonce: SpeechSessionNonce) -> Option<FocusLease<'_>> {
        let mut admission = self.focus_admission.lock().ok()?;
        if admission.closed || !self.can_prepare_focus(nonce) {
            return None;
        }
        admission.in_flight += 1;
        Some(FocusLease(self))
    }

    fn drain_focus_admission_for_shutdown(&self) {
        if let Ok(mut admission) = self.focus_admission.lock() {
            admission.closed = true;
            while admission.in_flight != 0 {
                admission = match self.focus_drained.wait(admission) {
                    Ok(value) => value,
                    Err(_) => return,
                };
            }
        }
    }

    fn can_prepare_focus(&self, nonce: SpeechSessionNonce) -> bool {
        !self.shutting_down.load(Ordering::Acquire)
            && self.generation.load(Ordering::Acquire) == nonce.0
            && self
                .inner
                .lock()
                .ok()
                .is_some_and(|inner| inner.controller.can_complete(nonce, self.now()))
    }

    /// While voice command mode is active: the session's own current status and nonce with
    /// `command: {kind: "busy"}`, i.e. `{status, nonce, command: {kind: "busy"}}`; before the capture exists that
    /// is `status: "idle"` with a null nonce. It is delivered to the speech indicator only, never to the top
    /// bar, so the mic control's session state cannot be nudged by it.
    fn command_mode_busy_event(&self) -> Option<SpeechStatusEvent> {
        let inner = self.inner.lock().ok()?;
        if inner.voice.dictation_allowed() {
            return None;
        }
        let status = inner.controller.status();
        Some(SpeechStatusEvent {
            status: status.status,
            nonce: status.nonce,
            error: None,
            finalization_reason: None,
            command: Some(VoiceFeedback::Busy),
        })
    }

    pub(crate) fn cancel_speech_preparation(&self, reservation_id: u64) {
        if let Ok(mut inner) = self.inner.lock() {
            if inner
                .prepared
                .as_ref()
                .is_some_and(|prepared| prepared.reservation_id == reservation_id)
            {
                inner.prepared = None;
            }
        }
    }

    pub(crate) fn prepare_speech_paste_target(
        &self,
    ) -> Option<crate::speech::SpeechHotkeyActivation> {
        use crate::speech::SpeechHotkeyActivation;
        if self.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        let reservation_id = {
            let Ok(mut inner) = self.inner.lock() else {
                return None;
            };
            if !inner.voice.dictation_allowed() {
                // Command mode owns the capture: the dictation hotkey must not stop or replace it.
                return None;
            }
            if inner.capture.is_some() || inner.controller.status().status != SpeechStatusKind::Idle
            {
                let status = inner.controller.status();
                return if status.status == SpeechStatusKind::Recording {
                    status
                        .nonce
                        .map(|nonce| SpeechHotkeyActivation::Stop { nonce: nonce })
                } else {
                    None
                };
            }
            inner.paste_target = None;
            if inner
                .prepared
                .as_ref()
                .is_some_and(|p| p.prepared_at.elapsed() < Duration::from_secs(2))
            {
                return None; // Duplicate hotkey while activation is pending.
            }
            inner.next_reservation = inner.next_reservation.wrapping_add(1);
            let id = inner.next_reservation;
            inner.prepared = Some(PreparedPasteTarget {
                reservation_id: id,
                target: None,
                prepared_at: Instant::now(),
                intent: SpeechIntent::Dictation,
            });
            id
        };
        // Native capture may wait on another window: never hold the runtime lock here.
        let target = crate::speech_target::capture_speech_paste_target().ok();
        if let Ok(mut inner) = self.inner.lock() {
            if inner.capture.is_some() || inner.controller.status().status != SpeechStatusKind::Idle
            {
                return None;
            }
            if let Some(prepared) = inner.prepared.as_mut() {
                if prepared.reservation_id == reservation_id {
                    prepared.target = target;
                    return Some(SpeechHotkeyActivation::Start {
                        reservation_id,
                        intent: SpeechIntent::Dictation,
                    });
                }
            }
        }
        None
    }

    fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

/// Starts the single-flight model load if none is running or done. Never blocks on the load:
/// the loader runs on its own blocking task and the pool wakes whoever waits. A missing or
/// invalid model fails here, immediately, so a press never records audio nobody can transcribe.
/// The loader is deliberately outside the shutdown worker group: ONNX session creation cannot
/// be cancelled, and exit must not wait on it (a late result is stale and dropped).
fn ensure_model_load(app: &AppHandle) -> Result<(), SpeechFailure> {
    let state = app.state::<SpeechRuntimeState>();
    let epoch = {
        let operation = state
            .model_operation
            .lock()
            .map_err(|_| SpeechFailure::StateRace)?;
        // A press racing an import keeps the historical model-unavailable code.
        if operation.importing {
            return Err(SpeechFailure::ModelLoadFailed);
        }
        operation.epoch
    };
    let ticket = match state.model_pool.begin_load() {
        LoadDecision::Start(ticket) => ticket,
        LoadDecision::AlreadyLoading | LoadDecision::AlreadyLoaded => return Ok(()),
        LoadDecision::ShuttingDown => return Err(SpeechFailure::ModelLoadFailed),
    };
    state.notify_model();
    let (path, source) = match resolve_model_resource(app) {
        Ok(found) => found,
        Err(_) => {
            finish_model_load(&state, ticket, epoch, None, Err(FailureKind::Missing));
            return Err(SpeechFailure::ModelLoadFailed);
        }
    };
    ensure_idle_task(&state);
    let app = app.clone();
    // The guard turns a loader panic, or a task that never runs, into a retryable failure.
    let guard = LoadGuard::new(ticket, move |ticket, loaded| {
        let state = app.state::<SpeechRuntimeState>();
        finish_model_load(&state, ticket, epoch, Some(source), loaded);
    });
    tauri::async_runtime::spawn_blocking(move || {
        let loaded = load_model(&path);
        guard.finish(loaded);
    });
    Ok(())
}

type LoadResult = Result<parakeet_rs::ParakeetTDT, FailureKind>;

/// Owns a load ticket until the result is published. Dropping it unpublished (the loader
/// panicked or its task was discarded at runtime shutdown) publishes `Failed`, so the pool
/// never stays `Loading` and the next use retries.
struct LoadGuard<F: FnOnce(LoadTicket, LoadResult)> {
    pending: Option<(LoadTicket, F)>,
}

impl<F: FnOnce(LoadTicket, LoadResult)> LoadGuard<F> {
    fn new(ticket: LoadTicket, publish: F) -> Self {
        Self {
            pending: Some((ticket, publish)),
        }
    }

    fn finish(mut self, loaded: LoadResult) {
        if let Some((ticket, publish)) = self.pending.take() {
            publish(ticket, loaded);
        }
    }
}

impl<F: FnOnce(LoadTicket, LoadResult)> Drop for LoadGuard<F> {
    fn drop(&mut self) {
        if let Some((ticket, publish)) = self.pending.take() {
            publish(ticket, Err(FailureKind::Failed));
        }
    }
}

fn load_model(path: &std::path::Path) -> Result<parakeet_rs::ParakeetTDT, FailureKind> {
    crate::speech_model::validate_parakeet_tdt_layout(path).map_err(|_| FailureKind::Missing)?;
    let started = std::time::Instant::now();
    let loaded = crate::speech_model::load_parakeet_tdt(path).map_err(|_| FailureKind::Failed);
    tracing::info!(
        load_ms = started.elapsed().as_millis() as u64,
        success = loaded.is_ok(),
        "speech model load finished"
    );
    loaded
}

/// Publishes a load result. The pool's epoch decides whether the model is kept; the operation
/// epoch decides whether source/error details are still current. A stale model is dropped here,
/// outside every lock.
fn finish_model_load(
    state: &SpeechRuntimeState,
    ticket: LoadTicket,
    operation_epoch: u64,
    source: Option<&'static str>,
    loaded: Result<parakeet_rs::ParakeetTDT, FailureKind>,
) {
    let failure = loaded.as_ref().err().copied();
    let outcome = state.model_pool.finish_load(ticket, loaded);
    if let Ok(mut operation) = state.model_operation.lock() {
        if operation.epoch == operation_epoch
            && !operation.importing
            && !state.shutting_down.load(Ordering::Acquire)
        {
            operation.source = source;
            operation.error = (failure == Some(FailureKind::Failed)).then(|| {
                "Model could not load. Import a matching Parakeet TDT int8 bundle.".into()
            });
        }
    }
    state.notify_model();
    drop(outcome);
}

/// Spawns the one idle-unload task, the first time a model can exist. It parks while nothing
/// is loaded, sleeps until the ready model would be idle, and exits at shutdown.
fn ensure_idle_task(state: &SpeechRuntimeState) {
    if state.idle_task_started.swap(true, Ordering::AcqRel) {
        return;
    }
    let pool = Arc::clone(&state.model_pool);
    let feed_app = state.feed_app.get().cloned();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-speech-model-idle".into())
        .spawn(move || {
            while let IdleStep::Unloaded(retired) = pool.idle_step(MODEL_IDLE_UNLOAD) {
                drop(retired);
                if let Some(app) = &feed_app {
                    crate::state_feed::notify(app, crate::state_feed::StateTopic::SpeechModel);
                }
            }
        });
    if spawned.is_err() {
        state.idle_task_started.store(false, Ordering::Release);
    }
}

/// `on_disk` is the model source when the layout validates on disk (no load).
fn model_status(
    state: &SpeechRuntimeState,
    on_disk: Option<&'static str>,
) -> Result<ModelStatus, String> {
    let operation = state.model_operation.lock().map_err(|_| GENERIC_ERROR)?;
    let installed = on_disk.is_some();
    let status = if operation.download.is_some() {
        "downloading"
    } else if operation.importing {
        "loading"
    } else if state.model_pool.state() == PoolState::Failed(FailureKind::Missing) && installed {
        // The files came back since the failed load; the next use retries.
        "unloaded"
    } else {
        state.model_pool.status(installed)
    };
    Ok(ModelStatus {
        state: status,
        source: operation.source.or(on_disk),
        error: operation.error.clone(),
        download: operation.download.clone(),
    })
}

fn model_on_disk(app: &AppHandle) -> Option<&'static str> {
    resolve_model_resource(app).ok().map(|(_, source)| source)
}

fn require_model_settings(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != crate::shell_windows::SETTINGS_PANEL_LABEL {
        return Err("Model management is available only in Settings.".into());
    }
    Ok(())
}

struct ImportReservation<'a> {
    state: &'a SpeechRuntimeState,
}
impl Drop for ImportReservation<'_> {
    fn drop(&mut self) {
        if let Ok(mut operation) = self.state.model_operation.lock() {
            operation.importing = false;
            operation.download = None;
            operation.download_cancel = None;
        }
        self.state.notify_model();
    }
}

#[derive(Clone, Copy)]
enum ModelImportKind {
    Archive,
    Folder,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn import_speech_model(
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<ImportModelResponse, IpcError> {
    require_model_settings(&window)?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    let work = app.state::<SpeechRuntimeState>().workers.enter()?;
    (tauri::async_runtime::spawn_blocking(move || {
        let (_admission, _work) = (admission, work);
        import_model_blocking(app, window, ModelImportKind::Archive)
    })
    .await
    .map_err(|_| "Model import could not complete. Try again.".to_owned())?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn import_speech_model_folder(
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<ImportModelResponse, IpcError> {
    require_model_settings(&window)?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    let work = app.state::<SpeechRuntimeState>().workers.enter()?;
    (tauri::async_runtime::spawn_blocking(move || {
        let (_admission, _work) = (admission, work);
        import_model_blocking(app, window, ModelImportKind::Folder)
    })
    .await
    .map_err(|_| "Model import could not complete. Try again.".to_owned())?)
    .map_err(IpcError::from)
}

fn import_model_blocking(
    app: AppHandle,
    window: tauri::WebviewWindow,
    kind: ModelImportKind,
) -> Result<ImportModelResponse, String> {
    use tauri_plugin_dialog::DialogExt;
    let state = app.state::<SpeechRuntimeState>();
    import_model_with(
        &state,
        kind,
        || {
            let picker = app.dialog().file().set_parent(&window);
            let selected = match kind {
                ModelImportKind::Archive => picker
                    .add_filter("Parakeet model archive", &["tar", "tar.gz", "tgz"])
                    .blocking_pick_file(),
                ModelImportKind::Folder => picker.blocking_pick_folder(),
            };
            selected
                .map(|selected| {
                    selected
                        .into_path()
                        .map_err(|_| "Choose a local model archive or folder.".to_owned())
                })
                .transpose()
        },
        || {
            app.path()
                .app_local_data_dir()
                .map_err(|_| "App model storage is unavailable.".to_owned())
        },
        |path| {
            crate::speech_model::load_parakeet_tdt(path)
                .map_err(|_| "Model could not load.".to_owned())
        },
        || model_on_disk(&app),
    )
}

/// Whether a model import may start: not exiting, not already importing, the model not
/// leased, and no capture or session in flight.
fn import_admission(
    shutting_down: bool,
    importing: bool,
    pool: PoolState,
    capture_active: bool,
    status: SpeechStatusKind,
) -> bool {
    !(shutting_down
        || importing
        || pool == PoolState::InUse
        || capture_active
        || matches!(
            status,
            SpeechStatusKind::Recording | SpeechStatusKind::Transcribing
        ))
}

fn import_model_with<C, D, L, S>(
    state: &SpeechRuntimeState,
    kind: ModelImportKind,
    choose: C,
    app_data: D,
    load: L,
    on_disk: S,
) -> Result<ImportModelResponse, String>
where
    C: FnOnce() -> Result<Option<PathBuf>, String>,
    D: FnOnce() -> Result<PathBuf, String>,
    L: FnOnce(&std::path::Path) -> Result<parakeet_rs::ParakeetTDT, String>,
    S: FnOnce() -> Option<&'static str>,
{
    let reservation = admit_model_operation(state, None)?;
    let result = choose().and_then(|selected| {
        if let Some(source) = selected {
            (|| {
                let data = app_data()?;
                let mut loaded = None;
                let validate = |path: &std::path::Path| {
                    loaded = Some(load(path)?);
                    Ok(())
                };
                let limits = crate::speech_model_install::InstallLimits::default();
                match kind {
                    ModelImportKind::Archive => crate::speech_model_install::install_archive(
                        &source, &data, limits, validate,
                    ),
                    ModelImportKind::Folder => crate::speech_model_install::install_directory(
                        &source, &data, limits, validate,
                    ),
                }?;
                publish_loaded_model(state, loaded)?;
                Ok(false)
            })()
        } else {
            Ok(true)
        }
    });
    finish_model_operation(state, reservation, result, on_disk)
}

/// Shared admission of a model import or download: not exiting, not already importing or downloading,
/// the model not leased, and no capture in flight. Reserves the model operation and bumps the epoch.
/// `download_cancel` marks the reservation as a one-click download.
fn admit_model_operation(
    state: &SpeechRuntimeState,
    download_cancel: Option<Arc<AtomicBool>>,
) -> Result<ImportReservation<'_>, String> {
    {
        let _commit = state.commit.lock_or_recover();
        let mut operation = state.model_operation.lock_or_recover();
        let inner = state.inner.lock_or_recover();
        if !import_admission(
            state.shutting_down.load(Ordering::Acquire),
            operation.importing,
            state.model_pool.state(),
            inner.capture.is_some(),
            inner.controller.status().status,
        ) {
            return Err("Speech is busy. Stop capture and wait before importing a model.".into());
        }
        operation.importing = true;
        if download_cancel.is_some() {
            // A new download starts without the previous failure message. (An import keeps it: the
            // existing contract is that a cancelled import leaves the last error visible.)
            operation.error = None;
            operation.download = Some(ModelDownload {
                received_bytes: crate::ipc::wire::SafeU64(0),
                total_bytes: crate::ipc::wire::SafeU64(0),
                file: String::new(),
            });
            operation.download_cancel = download_cancel;
        }
        // Invalidates in-flight loads before releasing admission; no late publication. A ready
        // model is kept: it stays valid if the operation is cancelled or fails.
        operation.epoch = operation.epoch.wrapping_add(1);
        state.model_pool.reset_unready();
        state.notify_model();
    }
    Ok(ImportReservation { state })
}

/// Hands a freshly installed, loader-validated model to the pool.
fn publish_loaded_model(
    state: &SpeechRuntimeState,
    loaded: Option<parakeet_rs::ParakeetTDT>,
) -> Result<(), String> {
    let model = loaded.ok_or_else(|| "Model could not load.".to_owned())?;
    let retired = state.model_pool.install(model).map_err(|_| {
        "Speech is busy. Stop capture and wait before importing a model.".to_owned()
    })?;
    ensure_idle_task(state);
    let mut operation = state.model_operation.lock_or_recover();
    operation.source = Some("installed");
    operation.error = None;
    drop(operation);
    // Model destruction can be slow; the pool never drops it under its lock.
    drop(retired);
    Ok(())
}

/// Stores a failure, releases the reservation and reports the resulting status.
fn finish_model_operation<S>(
    state: &SpeechRuntimeState,
    reservation: ImportReservation<'_>,
    result: Result<bool, String>,
    on_disk: S,
) -> Result<ImportModelResponse, String>
where
    S: FnOnce() -> Option<&'static str>,
{
    {
        let mut operation = state.model_operation.lock().map_err(|_| GENERIC_ERROR)?;
        if let Err(error) = &result {
            operation.error = Some(error.clone());
        }
    }
    drop(reservation);
    let cancelled = result?;
    let model = model_status(state, on_disk())?;
    Ok(ImportModelResponse { cancelled, model })
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn download_speech_model(
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<ImportModelResponse, IpcError> {
    require_model_settings(&window)?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    let work = app.state::<SpeechRuntimeState>().workers.enter()?;
    (tauri::async_runtime::spawn_blocking(move || {
        let (_admission, _work) = (admission, work);
        download_model_blocking(app)
    })
    .await
    .map_err(|_| "Model download could not complete. Try again.".to_owned())?)
    .map_err(IpcError::from)
}

/// Stops the running model download (a no-op when none runs). The download command then resolves as
/// cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) fn cancel_speech_model_download(
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), IpcError> {
    require_model_settings(&window)?;
    app.state::<SpeechRuntimeState>().request_download_cancel();
    Ok(())
}

fn download_model_blocking(app: AppHandle) -> Result<ImportModelResponse, String> {
    use crate::speech_model_download::{
        download_and_install, DownloadProgress, ProgressThrottle, MANIFEST,
    };
    let state = app.state::<SpeechRuntimeState>();
    download_model_with(
        &state,
        |cancel, validate| {
            let data = app
                .path()
                .app_local_data_dir()
                .map_err(|_| "App model storage is unavailable.".to_owned())?;
            let fetcher = HttpFetcher::new()?;
            let total = MANIFEST.total_bytes();
            let first = MANIFEST.files.first().map_or("", |file| file.name);
            state.report_download(&DownloadProgress {
                received_bytes: 0,
                total_bytes: total,
                file: first.to_owned(),
            });
            let mut throttle = ProgressThrottle::new(Duration::from_millis(250), 1);
            download_and_install(
                &fetcher,
                &MANIFEST,
                &data,
                cancel,
                &mut |progress| {
                    if throttle.should_emit(
                        Instant::now(),
                        progress.received_bytes,
                        progress.total_bytes,
                    ) {
                        state.report_download(&progress);
                    }
                },
                |dir| validate(dir),
            )
            .map_err(|error| error.to_string())
        },
        |path| {
            crate::speech_model::load_parakeet_tdt(path)
                .map_err(|_| "Model could not load.".to_owned())
        },
        || model_on_disk(&app),
    )
}

/// One-click model download transaction. `install` fetches and verifies into staging, calling `validate`
/// (the real loader) once on the complete set, and returns the published directory. Admission, epoch,
/// reservation and feed notifications are shared with the imports. A cancel request followed by an
/// install error is a cancellation, not a failure.
fn download_model_with<I, L, S>(
    state: &SpeechRuntimeState,
    install: I,
    load: L,
    on_disk: S,
) -> Result<ImportModelResponse, String>
where
    I: FnOnce(
        &AtomicBool,
        &mut dyn FnMut(&std::path::Path) -> Result<(), String>,
    ) -> Result<PathBuf, String>,
    L: FnOnce(&std::path::Path) -> Result<parakeet_rs::ParakeetTDT, String>,
    S: Fn() -> Option<&'static str>,
{
    // A model that is installed and not failed needs no download (the renderer gate is only a convenience).
    if on_disk().is_some() && !matches!(state.model_pool.state(), PoolState::Failed(_)) {
        return Err("A speech model is already installed.".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let reservation = admit_model_operation(state, Some(Arc::clone(&cancel)))?;
    let mut loaded = None;
    let mut load = Some(load);
    let installed = install(&cancel, &mut |path: &std::path::Path| {
        // Every byte is verified: the status moves from "downloading 100%" to "loading" (verifying).
        state.model_operation.lock_or_recover().download = None;
        state.notify_model();
        let load = load
            .take()
            .ok_or_else(|| "Model could not load.".to_owned())?;
        loaded = Some(load(path)?);
        Ok(())
    });
    let result = match installed {
        Ok(_) => publish_loaded_model(state, loaded).map(|()| false),
        Err(_) if cancel.load(Ordering::Acquire) => {
            if let Ok(mut operation) = state.model_operation.lock() {
                operation.error = None;
            }
            Ok(true)
        }
        Err(error) => Err(error),
    };
    finish_model_operation(state, reservation, result, on_disk)
}

/// How often a waiting transfer looks at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(100);

/// Streaming https fetcher for the pinned model. Built only inside the download command, never at
/// startup. Redirects stay on Hugging Face hosts; there is no total timeout (the model is large), only a
/// connect timeout and a per-read stall timeout.
struct HttpFetcher {
    client: reqwest::Client,
}

impl HttpFetcher {
    fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .user_agent("JasonShell")
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if crate::speech_model_download::redirect_allowed(
                    attempt.url().as_str(),
                    attempt.previous().len(),
                ) {
                    attempt.follow()
                } else {
                    attempt.error("redirect not allowed")
                }
            }))
            .build()
            .map_err(|_| "Download failed. Check your connection and try again.".to_owned())?;
        Ok(Self { client })
    }
}

impl crate::speech_model_download::ModelFetcher for HttpFetcher {
    fn fetch(
        &self,
        url: &str,
        sink: &mut dyn std::io::Write,
        cancel: &AtomicBool,
    ) -> Result<(), crate::speech_model_download::FetchError> {
        use crate::speech_model_download::FetchError;
        let client = self.client.clone();
        let url = url.to_owned();
        let network = |error: reqwest::Error| FetchError::Network(error.without_url().to_string());
        tauri::async_runtime::block_on(async move {
            // Every wait (request and each chunk) is raced against a short tick that watches the cancel
            // flag, so a stalled connection cannot delay cancel or exit; the response is dropped on cancel.
            let mut tick = tokio::time::interval(CANCEL_POLL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let send = client.get(&url).send();
            tokio::pin!(send);
            let mut response = loop {
                tokio::select! {
                    sent = &mut send => break sent.map_err(network)?,
                    _ = tick.tick() => {
                        if cancel.load(Ordering::Acquire) {
                            return Err(FetchError::Cancelled);
                        }
                    }
                }
            };
            if !response.status().is_success() {
                return Err(FetchError::Network(format!("HTTP {}", response.status())));
            }
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err(FetchError::Cancelled);
                }
                let next = response.chunk();
                tokio::pin!(next);
                let chunk = loop {
                    tokio::select! {
                        chunk = &mut next => break chunk.map_err(network)?,
                        _ = tick.tick() => {
                            if cancel.load(Ordering::Acquire) {
                                return Err(FetchError::Cancelled);
                            }
                        }
                    }
                };
                match chunk {
                    Some(chunk) => sink.write_all(&chunk).map_err(|_| FetchError::Aborted)?,
                    None => return Ok(()),
                }
            }
        })
    }
}

/// Speech commands share one FIFO lane: capture target -> start -> stop must apply in
/// invocation order, and the blocking UIA/cpal work stays off the IPC thread.
static SPEECH_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
const SPEECH_LANE_KEY: &str = "speech";

#[tauri::command]
#[specta::specta]
pub(crate) async fn capture_speech_paste_target(
    window: tauri::WebviewWindow,
    app: AppHandle,
    capture: Option<bool>,
) -> Result<crate::ipc::wire::SafeU64, IpcError> {
    crate::ipc::policy::authorize(&window, "capture_speech_paste_target")?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    (SPEECH_LANE
        .run(SPEECH_LANE_KEY, "capture_speech_paste_target", move || {
            let _admission = admission;
            let state = app.state::<SpeechRuntimeState>();
            capture_speech_paste_target_blocking(&state, capture)
        })
        .await)
        .map(crate::ipc::wire::SafeU64)
        .map_err(IpcError::from)
}

fn capture_speech_paste_target_blocking(
    state: &SpeechRuntimeState,
    capture: Option<bool>,
) -> Result<u64, String> {
    let reservation_id = {
        let mut inner = state.inner.lock().map_err(|_| GENERIC_ERROR.to_owned())?;
        if inner.capture.is_some()
            || inner.controller.status().status != SpeechStatusKind::Idle
            || !inner.voice.dictation_allowed()
        {
            return Err("Speech is busy".into());
        }
        inner.next_reservation = inner.next_reservation.wrapping_add(1);
        let id = inner.next_reservation;
        inner.prepared = Some(PreparedPasteTarget {
            reservation_id: id,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        id
    };
    let target = if capture.unwrap_or(true) {
        crate::speech_target::capture_speech_paste_target().ok()
    } else {
        None
    };
    let mut inner = state.inner.lock().map_err(|_| GENERIC_ERROR.to_owned())?;
    if inner.capture.is_some()
        || inner.controller.status().status != SpeechStatusKind::Idle
        || inner
            .prepared
            .as_ref()
            .is_none_or(|p| p.reservation_id != reservation_id)
    {
        return Err("Speech is busy".into());
    }
    inner.prepared.as_mut().unwrap().target = target;
    Ok(reservation_id)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn start_speech_capture(
    window: tauri::WebviewWindow,
    app: AppHandle,
    request: StartSpeechCaptureRequest,
) -> Result<StartSpeechCaptureResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "start_speech_capture")?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    (SPEECH_LANE
        .run(SPEECH_LANE_KEY, "start_speech_capture", move || {
            let _admission = admission;
            let state = app.state::<SpeechRuntimeState>();
            start_speech_capture_blocking(app.clone(), &state, request)
        })
        .await)
        .map_err(IpcError::from)
}

fn start_speech_capture_blocking(
    app: AppHandle,
    state: &SpeechRuntimeState,
    request: StartSpeechCaptureRequest,
) -> Result<StartSpeechCaptureResponse, String> {
    let commit = state.commit.lock().map_err(|_| GENERIC_ERROR)?;
    if state
        .model_operation
        .lock()
        .map_err(|_| GENERIC_ERROR)?
        .importing
    {
        return Err("Model import is in progress. Wait before starting speech.".into());
    }
    if state.shutting_down.load(Ordering::Acquire) {
        state
            .inner
            .lock()
            .ok()
            .map(|mut inner| inner.prepared = None);
        return Err(GENERIC_ERROR.into());
    }
    // The voice session this capture belongs to (0 for dictation): the worker presents its own id.
    let mut voice_session = 0_u64;
    let event = {
        let mut inner = state.inner.lock().map_err(|_| GENERIC_ERROR)?;
        if inner.capture.is_some() {
            return Err("Speech is busy".into());
        }
        if !inner.matches_prepared_request(request)
            || inner.prepared.as_ref().is_none_or(|prepared| {
                prepared.reservation_id != request.reservation_id
                    || prepared.prepared_at.elapsed() >= Duration::from_secs(2)
            })
        {
            return Err(crate::speech::SPEECH_STATE_ERROR.into());
        }
        // A command capture exists only while command mode is listening; dictation never starts during it.
        let listening = matches!(inner.voice.state(), VoiceState::Listening { .. });
        if (request.intent == SpeechIntent::Command) != listening {
            inner.prepared = None;
            if request.intent == SpeechIntent::Command {
                inner.voice.fail();
            }
            return Err(crate::speech::SPEECH_STATE_ERROR.into());
        }
        let mut event = match inner.controller.start(state.now()) {
            Ok(event) => event,
            Err(error) => {
                inner.prepared = None;
                if request.intent == SpeechIntent::Command {
                    inner.voice.fail();
                }
                return Err(error.to_owned());
            }
        };
        inner.session_intent = request.intent;
        if request.intent == SpeechIntent::Command {
            event.command = Some(VoiceFeedback::Listening);
            voice_session = inner.voice.session();
        }
        // Consume the prepared snapshot, never recapture the UI's foreground.
        let prepared_target = inner.paste_target.take();
        let target = inner.prepared.take().and_then(|prepared| prepared.target);
        inner.paste_target = Some(SessionPasteTarget {
            nonce: event.nonce.ok_or(GENERIC_ERROR)?,
            target,
        });
        // Option<SessionPasteTarget> has no Drop glue: nothing to release here.
        let _ = prepared_target;
        event
    };
    let nonce = event.nonce.ok_or_else(|| GENERIC_ERROR.to_string())?;
    // Reserve the controller session, then start the lazy model load. It never blocks the
    // press: capture and the Recording state proceed while the worker waits for the model.
    // A missing or invalid model fails right here instead of recording for nothing.
    if let Err(failure) = ensure_model_load(&app) {
        recover_failed_stop_with(&app, &state, nonce, failure);
        return Err(failure.code().to_owned());
    }
    let (stream, intake_slot, tail, sample_rate, channels, health, meter) =
        match create_capture_stream() {
            Ok(capture) => capture,
            Err(_) => {
                recover_failed_stop_with(&app, &state, nonce, SpeechFailure::CaptureStreamError);
                report_capture_start_failure();
                return Err(capture_start_error_code());
            }
        };
    let (intake, receiver) = BoundedIntake::prepared(nonce, nonce.0);
    let intake = Arc::new(intake);
    if intake_slot.set(Arc::clone(&intake)).is_err() {
        recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
        return Err(GENERIC_ERROR.into());
    }
    if stream.play().is_err() {
        recover_failed_stop_with(&app, &state, nonce, SpeechFailure::CaptureStreamError);
        report_capture_start_failure();
        return Err(capture_start_error_code());
    }
    let activated_at = Instant::now();
    if intake.activate(activated_at).is_err() {
        recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
        return Err(GENERIC_ERROR.into());
    }
    if state.shutting_down.load(Ordering::Acquire) {
        intake.first_close(InputCloseReason::Shutdown);
        recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
        return Err(GENERIC_ERROR.into());
    }
    let mut inner = match state.inner.lock() {
        Ok(inner) => inner,
        Err(_) => {
            recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
            return Err(GENERIC_ERROR.into());
        }
    };
    inner.capture = Some(Capture {
        stream,
        intake: Arc::clone(&intake),
        tail,
        sample_rate,
        channels,
        health,
        meter,
    });
    drop(inner);
    state.generation.store(nonce.0, Ordering::Release);
    let worker_app = app.clone();
    // The capture is installed: any error from here releases it (a closed worker admission is thought
    // unreachable under the commit gate, but a live capture must never outlive a failed start).
    let work = match state.workers.enter() {
        Ok(work) => work,
        Err(error) => {
            let rollback = state
                .inner
                .lock()
                .ok()
                .and_then(|mut inner| inner.capture.take());
            if let Some(capture) = rollback {
                capture.intake.first_close(InputCloseReason::SafeFailure);
                drop(capture);
            }
            recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
            return Err(error);
        }
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _work = work;
        run_streaming_worker(
            worker_app,
            nonce,
            nonce.0,
            (request.intent, voice_session),
            intake,
            receiver,
        )
    });
    emit(&app, &event);
    drop(commit);
    apply_indicator_visibility(app.clone(), event.clone());
    schedule_capture_health(app.clone(), nonce);
    schedule_voice_level_updates(app.clone(), nonce);
    schedule_recording_limit(app, nonce, activated_at);
    Ok(StartSpeechCaptureResponse {
        nonce,
        status: SpeechStatusKind::Recording,
    })
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn stop_speech_capture(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, SpeechRuntimeState>,
    request: StopSpeechCaptureRequest,
) -> Result<crate::speech::SpeechStatusResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "stop_speech_capture")?;
    let admission = crate::graceful_exit::admit_mutation(&app)?;
    let work = state.workers.enter()?;
    (SPEECH_LANE
        .run(SPEECH_LANE_KEY, "stop_speech_capture", move || {
            let (_admission, _work) = (admission, work);
            let state = app.state::<SpeechRuntimeState>();
            stop_speech_capture_blocking(app.clone(), &state, request)
        })
        .await)
        .map_err(IpcError::from)
}

fn stop_speech_capture_blocking(
    app: AppHandle,
    state: &SpeechRuntimeState,
    request: StopSpeechCaptureRequest,
) -> Result<crate::speech::SpeechStatusResponse, String> {
    let _commit = state.commit.lock().map_err(|_| GENERIC_ERROR)?;
    let (event, capture) = {
        let mut inner = state.inner.lock().map_err(|_| GENERIC_ERROR)?;
        let event = inner
            .controller
            .stop(request.nonce, state.now())
            .map_err(|_| GENERIC_ERROR.to_string())?;
        let Some(capture) = inner.capture.take() else {
            let _ = recover_post_stop_failure(&mut inner.controller, request.nonce, state.now());
            state.invalidate();
            return Err(GENERIC_ERROR.into());
        };
        (event, capture)
    };
    // Keep lifecycle publication serialized through the complete stop handoff.
    // This runs on the retained blocking worker, with `inner` released. CPAL's
    // callbacks never acquire `commit` (their tail access is try_lock), so the
    // stream join cannot wait back on this gate. Releasing it here permits stale
    // Transcribing publication after shutdown/new-generation terminal state.
    emit(&app, &event);
    let Capture {
        stream,
        intake,
        sample_rate,
        channels,
        health,
        tail,
        meter: _,
    } = capture;
    drop(stream);
    handoff_tail(&intake, &tail, &health);
    intake.first_close(InputCloseReason::Finish);
    if let Some(failure) = capture_failure(&health) {
        debug_diagnostic(
            request.nonce,
            failure,
            Duration::ZERO,
            sample_rate,
            channels,
            0,
            true,
            0.0,
        );
        recover_failed_stop_with(&app, &state, request.nonce, failure);
        return Err(GENERIC_ERROR.into());
    }
    drop(intake);
    schedule_transcription_limit(app, request.nonce);
    Ok(crate::speech::SpeechStatusResponse {
        status: SpeechStatusKind::Transcribing,
        nonce: Some(request.nonce),
    })
}

/// Session-end unload predicate: true when no newer session needs the model. The ending session's
/// own status (Copied/Error/CommandDone/Idle, or a stuck Transcribing/Recording of its own nonce)
/// never blocks; shutdown, an active capture, or Recording/Transcribing for another nonce does.
/// Generation is deliberately not compared: cancel/failure bump it with no newer session.
fn session_end_unload_allowed(state: &SpeechRuntimeState, nonce: SpeechSessionNonce) -> bool {
    if state.shutting_down.load(Ordering::Acquire) {
        return false;
    }
    let Ok(inner) = state.inner.lock() else {
        return false;
    };
    if inner.capture.is_some() {
        return false;
    }
    let status = inner.controller.status();
    !(matches!(
        status.status,
        SpeechStatusKind::Recording | SpeechStatusKind::Transcribing
    ) && status.nonce != Some(nonce))
}

/// Runs `publish` (the session's terminal work), then unloads the model if `allowed()`. The
/// retired model is returned so the caller drops it with no lock held.
fn unload_after_session<M: Send + 'static, R>(
    pool: &ModelPool<M>,
    publish: impl FnOnce() -> R,
    allowed: impl FnOnce() -> bool,
) -> (R, Option<Retired<M>>) {
    let result = publish();
    let retired = if allowed() { pool.unload_now() } else { None };
    (result, retired)
}

fn run_streaming_worker(
    app: AppHandle,
    nonce: SpeechSessionNonce,
    generation: u64,
    session: (SpeechIntent, u64),
    intake: Arc<BoundedIntake>,
    receiver: Receiver<WorkerMessage>,
) {
    let state = app.state::<SpeechRuntimeState>();
    let ((), retired) = unload_after_session(
        &state.model_pool,
        || run_streaming_session(app.clone(), nonce, generation, session, intake, receiver),
        || session_end_unload_allowed(&state, nonce),
    );
    if let Some(retired) = retired {
        // Terminal event is already emitted and no lock is held here.
        drop(retired);
        state.notify_model();
    }
}

fn run_streaming_session(
    app: AppHandle,
    nonce: SpeechSessionNonce,
    generation: u64,
    (intent, voice_session): (SpeechIntent, u64),
    intake: Arc<BoundedIntake>,
    receiver: Receiver<WorkerMessage>,
) {
    let started = Instant::now();
    let mut window = StreamingWindow::default();
    let result: Result<_, SpeechFailure> = (|| {
        // Capture and the Recording state do not wait for the lazy model: audio keeps
        // draining into `window` while it loads, then replays in order.
        let mut model = acquire_model_buffering(&app, &intake, &receiver, &mut window)?;
        let mut run = |segments: &VecDeque<Box<[f32]>>, transcript: &mut String, last: bool| {
            transcribe_window(&mut model, segments, transcript, last)
        };
        window.process(&mut run)?;
        while let Some(message) = intake.recv_until_closed(&receiver) {
            match message {
                WorkerMessage::Segment(segment) => {
                    window.accept(segment)?;
                    window.process(&mut run)?;
                }
            }
        }
        while let Ok(WorkerMessage::Segment(segment)) = receiver.try_recv() {
            window.accept(segment)?;
        }
        window.flush_tail();
        if window.sample_count < MIN_CAPTURE_SAMPLES {
            return Err(if window.sample_count == 0 {
                SpeechFailure::CaptureEmpty
            } else {
                SpeechFailure::CaptureShort
            });
        }
        if !window.pending.is_empty() {
            window.transcribe(&mut run, true)?;
        }
        // Inference is done: hand the model back before clipboard and paste work.
        model.release();
        wait_for_finalizing(&app, nonce)?;
        let state = app.state::<SpeechRuntimeState>();
        let current_generation = state.generation.load(Ordering::Acquire);
        if generation != current_generation || !intake.can_commit(nonce, current_generation) {
            return Err(SpeechFailure::StateRace);
        }
        let text = window.transcript.trim();
        if text.is_empty() {
            return Err(SpeechFailure::TranscriptEmpty);
        }
        if intent == SpeechIntent::Command {
            return finish_command_session(&app, &state, nonce, voice_session, text);
        }
        let _commit = state.commit.lock().map_err(|_| SpeechFailure::StateRace)?;
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return Err(SpeechFailure::StateRace);
        }
        let paste_target = state
            .inner
            .lock()
            .map_err(|_| SpeechFailure::StateRace)
            .and_then(|mut inner| {
                if !inner.controller.can_complete(nonce, state.now()) {
                    return Err(SpeechFailure::StateRace);
                }
                Ok(inner
                    .take_session_target(nonce)
                    .and_then(|slot| slot.target))
            })?;
        drop(_commit);
        publish_recorded_if_current(
            &state,
            nonce,
            text,
            || state.now(),
            || {
                publish_transcript(
                    text,
                    paste_target,
                    crate::speech_target::target_blocks_paste,
                    crate::speech_clipboard::write_unicode_text,
                    |paste_target| {
                        crate::speech_clipboard::paste_with_restore(text, PASTE_RESTORE_DELAY, || {
                    if state.shutting_down.load(Ordering::Acquire)
                        || state.generation.load(Ordering::Acquire) != nonce.0
                        || !state.can_prepare_focus(nonce)
                    {
                        return Err(
                            crate::speech_clipboard::ClipboardFailure::PasteTargetUnavailable,
                        );
                    }
                    let focus_lease = state
                        .admit_focus(nonce)
                        .ok_or(crate::speech_clipboard::ClipboardFailure::PasteTargetUnavailable)?;
                    crate::speech_target::prepare_captured_target(paste_target)
                        .map_err(map_paste_failure)?;
                    drop(focus_lease);
                    crate::speech_target::release_held_modifiers();
                    let _delivery = state.delivery.lock().map_err(|_| {
                        crate::speech_clipboard::ClipboardFailure::PasteTargetUnavailable
                    })?;
                    if state.shutting_down.load(Ordering::Acquire)
                        || state.generation.load(Ordering::Acquire) != nonce.0
                    {
                        return Err(
                            crate::speech_clipboard::ClipboardFailure::PasteTargetUnavailable,
                        );
                    }
                    let authorized = state
                        .inner
                        .lock()
                        .ok()
                        .is_some_and(|inner| inner.controller.can_complete(nonce, state.now()));
                    if !authorized {
                        return Err(
                            crate::speech_clipboard::ClipboardFailure::PasteTargetUnavailable,
                        );
                    }
                    use crate::speech_target::inject_to_prepared_target as paste_to_captured_target;
                    paste_to_captured_target(paste_target).map_err(map_paste_failure)
                        })
                        .map(|_restore| ())
                    },
                )
            },
        )
    })();
    let state = app.state::<SpeechRuntimeState>();
    let event = match result {
        Ok(event) => Some(event),
        Err(failure) => {
            if !matches!(failure, SpeechFailure::Clipboard(_)) {
                debug_diagnostic(
                    nonce,
                    failure,
                    started.elapsed(),
                    TARGET_RATE,
                    1,
                    window.sample_count,
                    true,
                    0.0,
                );
            }
            if fail_recording_session(&app, nonce, failure) {
                return;
            }
            let _commit = match state.commit.lock() {
                Ok(value) => value,
                Err(_) => return,
            };
            if state.shutting_down.load(Ordering::Acquire)
                || state.generation.load(Ordering::Acquire) != nonce.0
            {
                return;
            }
            state.inner.lock().ok().and_then(|mut inner| {
                let mut event =
                    inner
                        .controller
                        .complete_error_code(nonce, state.now(), failure.code())?;
                inner.tag_command_failure(&mut event);
                Some(event)
            })
        }
    };
    if let Some(event) = event {
        let _commit = match state.commit.lock() {
            Ok(value) => value,
            Err(_) => return,
        };
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return;
        }
        emit(&app, &event);
        schedule_terminal_reset_for(app.clone(), nonce, &event);
    }
}

/// Command sessions only: the transcript goes to the voice matcher and nowhere else. Nothing here touches the
/// history, the clipboard, paste, logs or events, and the text is dropped when this function returns.
fn finish_command_session(
    app: &AppHandle,
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    voice_session: u64,
    text: &str,
) -> Result<SpeechStatusEvent, SpeechFailure> {
    {
        let _commit = state.commit.lock().map_err(|_| SpeechFailure::StateRace)?;
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return Err(SpeechFailure::StateRace);
        }
        let mut inner = state.inner.lock().map_err(|_| SpeechFailure::StateRace)?;
        if !inner.controller.can_complete(nonce, state.now()) {
            return Err(SpeechFailure::StateRace);
        }
        // A cancelled, timed-out or duplicate session is dropped here: its transcript must not run.
        if !inner.voice.on_transcript(voice_session) {
            return Err(SpeechFailure::StateRace);
        }
    }
    let mut sink = CommandSink {
        app,
        feedback: VoiceFeedback::Error,
    };
    route_transcript(
        SpeechIntent::Command,
        Transcript::new(text.to_string()),
        &mut sink,
    );
    let feedback = sink.feedback;
    let _commit = state.commit.lock().map_err(|_| SpeechFailure::StateRace)?;
    if state.shutting_down.load(Ordering::Acquire)
        || state.generation.load(Ordering::Acquire) != nonce.0
    {
        return Err(SpeechFailure::StateRace);
    }
    state
        .inner
        .lock()
        .map_err(|_| SpeechFailure::StateRace)?
        .controller
        .complete_command(nonce, state.now(), feedback)
        .ok_or(SpeechFailure::StateRace)
}

/// The command side of `route_transcript`. The dictation side is never reached for a command session.
struct CommandSink<'a> {
    app: &'a AppHandle,
    feedback: VoiceFeedback,
}

impl TranscriptSinks for CommandSink<'_> {
    fn dictation(&mut self, _transcript: Transcript) {}

    fn command(&mut self, transcript: Transcript) {
        self.feedback = crate::shell_executor::run_voice_transcript(self.app, transcript.as_str());
    }
}

#[tracing::instrument(level = "debug", name = "speech_transcribe", skip_all, fields(segments = segments.len(), final_window))]
fn transcribe_window(
    model: &mut parakeet_rs::ParakeetTDT,
    segments: &VecDeque<Box<[f32]>>,
    transcript: &mut String,
    final_window: bool,
) -> Result<(), SpeechFailure> {
    let sample_count = segments.iter().map(|segment| segment.len()).sum();
    let mut audio = Vec::with_capacity(sample_count);
    for segment in segments {
        audio.extend_from_slice(segment);
    }
    validate_audio(&audio)?;
    let result = model
        .transcribe_samples(audio, TARGET_RATE, 1, None)
        .map_err(|_| SpeechFailure::AsrFailed)?;
    merge_tdt_window(transcript, &result.text, final_window);
    Ok(())
}

/// Finite-window state for one session: audio accepted but not yet windowed (`backlog`, which
/// is also the bounded pre-model buffer), the active window, and the merged transcript.
#[derive(Default)]
struct StreamingWindow {
    backlog: VecDeque<Box<[f32]>>,
    backlog_samples: usize,
    pending: VecDeque<Box<[f32]>>,
    new_segments: usize,
    sample_count: usize,
    transcript: String,
}

impl StreamingWindow {
    /// Takes ownership of one captured segment. The backlog is bounded by the recording cap.
    fn accept(&mut self, segment: Box<[f32]>) -> Result<(), SpeechFailure> {
        if self.backlog_samples + segment.len() > MAX_BUFFERED_SAMPLES {
            return Err(SpeechFailure::StateRace);
        }
        self.sample_count += segment.len();
        self.backlog_samples += segment.len();
        self.backlog.push_back(segment);
        Ok(())
    }

    /// Feeds accepted segments through the window/overlap logic in capture order.
    fn process(&mut self, transcriber: &mut WindowTranscriber<'_>) -> Result<(), SpeechFailure> {
        while let Some(segment) = self.backlog.pop_front() {
            self.backlog_samples -= segment.len();
            self.pending.push_back(segment);
            self.new_segments += 1;
            if self.pending.len() == WINDOW_SEGMENTS {
                self.transcribe(transcriber, false)?;
                for _ in 0..WINDOW_SEGMENTS - OVERLAP_SEGMENTS {
                    self.pending.pop_front();
                }
                self.new_segments = 0;
            }
        }
        Ok(())
    }

    /// Tail segments after input close join the final window without a mid-stream window.
    fn flush_tail(&mut self) {
        while let Some(segment) = self.backlog.pop_front() {
            self.backlog_samples -= segment.len();
            self.pending.push_back(segment);
            self.new_segments += 1;
        }
    }

    fn transcribe(
        &mut self,
        transcriber: &mut WindowTranscriber<'_>,
        final_window: bool,
    ) -> Result<(), SpeechFailure> {
        transcriber(&self.pending, &mut self.transcript, final_window)
    }
}

/// Runs one finite window: `(segments, transcript, final_window)`. Production binds the
/// leased model through [`transcribe_window`]; tests inject a recording fake.
type WindowTranscriber<'a> =
    dyn FnMut(&VecDeque<Box<[f32]>>, &mut String, bool) -> Result<(), SpeechFailure> + 'a;

/// Waits for the lazily loading model while draining captured audio, so the bounded intake
/// queue (about five seconds) cannot overflow during a multi-second cold load. Waits without
/// a deadline while recording; once input closes it is bounded by the finalization limit.
fn acquire_model_buffering(
    app: &AppHandle,
    intake: &BoundedIntake,
    receiver: &Receiver<WorkerMessage>,
    window: &mut StreamingWindow,
) -> Result<Lease<parakeet_rs::ParakeetTDT>, SpeechFailure> {
    let state = app.state::<SpeechRuntimeState>();
    let cancelled = || state.shutting_down.load(Ordering::Acquire) || intake_cancelled(intake);
    acquire_with_buffering(
        &state.model_pool,
        intake,
        receiver,
        window,
        BufferingWait {
            cancelled: &cancelled,
            now: &Instant::now,
            finalization_timeout: FINALIZATION_TIMEOUT,
            poll_slice: MODEL_POLL_SLICE,
        },
        &mut || ensure_model_load(app),
    )
}

/// Inputs injected into [`acquire_with_buffering`]: cancellation, the clock, and the bounds.
struct BufferingWait<'a> {
    cancelled: &'a (dyn Fn() -> bool + Sync),
    now: &'a dyn Fn() -> Instant,
    /// Longest wait for the model once input has closed.
    finalization_timeout: Duration,
    /// Longest pool wait between intake drains.
    poll_slice: Duration,
}

fn intake_cancelled(intake: &BoundedIntake) -> bool {
    matches!(
        intake.reason(),
        Some(InputCloseReason::Cancel | InputCloseReason::Shutdown | InputCloseReason::SafeFailure)
    )
}

/// Generic core of [`acquire_model_buffering`]. `reload` restarts the load when the model was
/// idle-unloaded between the press and the acquire.
fn acquire_with_buffering<M: Send + 'static>(
    pool: &Arc<ModelPool<M>>,
    intake: &BoundedIntake,
    receiver: &Receiver<WorkerMessage>,
    window: &mut StreamingWindow,
    wait: BufferingWait<'_>,
    reload: &mut dyn FnMut() -> Result<(), SpeechFailure>,
) -> Result<Lease<M>, SpeechFailure> {
    let mut closed_at = None;
    loop {
        if closed_at.is_none() && intake.is_closed() {
            closed_at = Some((wait.now)());
        }
        let deadline = closed_at.map(|at| at + wait.finalization_timeout);
        let slice_end = (wait.now)() + wait.poll_slice;
        let acquire = AcquireWait {
            deadline: Some(deadline.map_or(slice_end, |limit| limit.min(slice_end))),
            cancelled: wait.cancelled,
        };
        match pool.acquire(acquire) {
            Ok(lease) => return Ok(lease),
            Err(AcquireError::Timeout) => {
                while let Ok(WorkerMessage::Segment(segment)) = receiver.try_recv() {
                    window.accept(segment)?;
                }
                if deadline.is_some_and(|limit| (wait.now)() >= limit) {
                    return Err(SpeechFailure::Timeout);
                }
            }
            // Idle-unloaded between the press and now: load again.
            Err(AcquireError::NotLoaded) => reload()?,
            Err(AcquireError::Cancelled | AcquireError::Shutdown) => {
                return Err(SpeechFailure::StateRace);
            }
            Err(AcquireError::Busy | AcquireError::LoadFailed(_)) => {
                return Err(SpeechFailure::ModelLoadFailed);
            }
        }
    }
}

/// A worker failure while the session is still Recording (for example the model failed to
/// load): end the session with the failure's safe code and release the capture. Returns false
/// when the session is no longer recording, so the normal finalization path reports it.
fn fail_recording_session(
    app: &AppHandle,
    nonce: SpeechSessionNonce,
    failure: SpeechFailure,
) -> bool {
    let state = app.state::<SpeechRuntimeState>();
    let Ok(_commit) = state.commit.lock() else {
        return false;
    };
    if state.shutting_down.load(Ordering::Acquire)
        || state.generation.load(Ordering::Acquire) != nonce.0
    {
        return false;
    }
    let capture = state.inner.lock().ok().and_then(|mut inner| {
        let status = inner.controller.status();
        (status.status == SpeechStatusKind::Recording && status.nonce == Some(nonce))
            .then(|| inner.capture.take())
    });
    let Some(capture) = capture else {
        return false;
    };
    if let Some(capture) = capture {
        capture.intake.first_close(InputCloseReason::SafeFailure);
        // CPAL callbacks never take `commit`, so joining the stream here cannot deadlock.
        drop(capture);
    }
    recover_failed_stop_with(app, &state, nonce, failure);
    true
}

fn wait_for_finalizing(app: &AppHandle, nonce: SpeechSessionNonce) -> Result<(), SpeechFailure> {
    let deadline = Instant::now() + FINALIZATION_TIMEOUT;
    while Instant::now() < deadline {
        let state = app.state::<SpeechRuntimeState>();
        let status = state
            .inner
            .lock()
            .map_err(|_| SpeechFailure::StateRace)?
            .controller
            .status();
        if status.nonce != Some(nonce) {
            return Err(SpeechFailure::StateRace);
        }
        if status.status == SpeechStatusKind::Transcribing {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Err(SpeechFailure::Timeout)
}

#[cfg(test)]
fn complete_authorized_publish(
    controller: &mut SpeechController,
    nonce: SpeechSessionNonce,
    authorized_at: Duration,
) -> Option<SpeechStatusEvent> {
    controller.complete_copied(nonce, authorized_at)
}

#[cfg(test)]
fn publish_if_current<N, P>(
    controller: &mut SpeechController,
    nonce: SpeechSessionNonce,
    now: N,
    publish: P,
) -> Option<SpeechStatusEvent>
where
    N: FnMut() -> Duration,
    P: FnOnce() -> Result<(), ()>,
{
    let mut now = now;
    let publish_at = now();
    if !controller.can_complete(nonce, publish_at) {
        return controller.complete_error(nonce, publish_at);
    }
    publish().ok()?;
    complete_authorized_publish(controller, nonce, publish_at)
}

fn publish_recorded_if_current<N, P>(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    transcript: &str,
    mut now: N,
    publish: P,
) -> Result<SpeechStatusEvent, SpeechFailure>
where
    N: FnMut() -> Duration,
    P: FnOnce() -> Result<(), crate::speech_clipboard::ClipboardFailure>,
{
    // Shutdown takes this gate before it invalidates the session. Once delivery
    // starts, shutdown waits; when shutdown wins first, this preflight observes
    // the invalidated generation and sends no native input.
    // Native clipboard/focus work is outside the short final injection gate.
    // `state.delivery` protects only bounded_native_delivery (the final identity
    // check and SendInput), never clipboard publication or focus restoration.
    let publish_at = now();
    {
        // The commit gate only guards authorization. Clipboard and SendInput can block,
        // so they must run after this short critical section is released.
        let _commit = state.commit.lock().map_err(|_| SpeechFailure::StateRace)?;
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return Err(SpeechFailure::StateRace);
        }
        if !state
            .inner
            .lock()
            .map_err(|_| SpeechFailure::StateRace)?
            .controller
            .can_complete(nonce, publish_at)
        {
            return state
                .inner
                .lock()
                .map_err(|_| SpeechFailure::StateRace)?
                .controller
                .complete_error_code(nonce, publish_at, SpeechFailure::Timeout.code())
                .ok_or(SpeechFailure::StateRace);
        }
        insert_history_attempt(state, nonce, transcript).map_err(|_| SpeechFailure::StateRace)?;
    }

    if let Err(failure) = publish() {
        update_history_outcome(state, nonce, failure.code())
            .map_err(|_| SpeechFailure::StateRace)?;
        return Err(SpeechFailure::Clipboard(failure));
    }
    let event = {
        let _commit = state.commit.lock().map_err(|_| SpeechFailure::StateRace)?;
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return Err(SpeechFailure::StateRace);
        }
        state
            .inner
            .lock()
            .map_err(|_| SpeechFailure::StateRace)?
            .controller
            .complete_copied(nonce, publish_at)
            .ok_or(SpeechFailure::StateRace)?
    };
    update_history_outcome(state, nonce, "copied").map_err(|_| SpeechFailure::StateRace)?;
    Ok(event)
}

fn recover_post_stop_failure(
    controller: &mut SpeechController,
    nonce: SpeechSessionNonce,
    now: Duration,
) -> Option<SpeechStatusEvent> {
    controller.complete_error(nonce, now)
}

fn recover_failed_stop_with(
    app: &AppHandle,
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    failure: SpeechFailure,
) {
    state.invalidate();
    let event = state.inner.lock().ok().and_then(|mut inner| {
        inner.paste_target = None;
        inner.prepared = None;
        if inner.controller.status().status == SpeechStatusKind::Recording {
            let _ = inner.controller.stop(nonce, state.now());
        }
        let mut event = inner
            .controller
            .complete_error_code(nonce, state.now(), failure.code())?;
        inner.tag_command_failure(&mut event);
        Some(event)
    });
    if let Some(event) = event {
        emit(app, &event);
        schedule_terminal_reset_for(app.clone(), nonce, &event);
    }
}

fn expire_transcription_and_invalidate(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    now: Duration,
) -> Option<SpeechStatusEvent> {
    let mut inner = state.inner.lock().ok()?;
    let mut event = inner.controller.expire_transcription(nonce, now)?;
    inner.tag_command_failure(&mut event);
    inner.paste_target = None;
    inner.prepared = None;
    state.invalidate();
    Some(event)
}

#[cfg(test)]
fn expire_recording_and_invalidate(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    now: Duration,
) -> Option<(SpeechStatusEvent, Option<Capture>)> {
    let mut inner = state.inner.lock().ok()?;
    let event = inner.controller.expire_recording(nonce, now)?;
    inner.paste_target = None;
    inner.prepared = None;
    let capture = inner.capture.take();
    state.invalidate();
    Some((event, capture))
}

fn reset_terminal_if_current(
    state: &SpeechRuntimeState,
    nonce: SpeechSessionNonce,
    generation: u64,
) -> Option<SpeechStatusEvent> {
    let _commit = state.commit.lock().ok()?;
    if state.shutting_down.load(Ordering::Acquire)
        || state.generation.load(Ordering::Acquire) != generation
    {
        return None;
    }
    let mut inner = state.inner.lock().ok()?;
    let event = inner.controller.reset(nonce)?;
    inner.paste_target = None;
    inner.prepared = None;
    Some(event)
}

/// A finished voice command lingers long enough to read its feedback line.
const COMMAND_FEEDBACK_DELAY: Duration = Duration::from_millis(2500);

fn schedule_terminal_reset_for(
    app: AppHandle,
    nonce: SpeechSessionNonce,
    event: &SpeechStatusEvent,
) {
    let delay = if event.command.is_some() {
        COMMAND_FEEDBACK_DELAY
    } else {
        TERMINAL_RESET_DELAY
    };
    schedule_terminal_reset_after(app, nonce, delay);
}

fn schedule_terminal_reset(app: AppHandle, nonce: SpeechSessionNonce) {
    schedule_terminal_reset_after(app, nonce, TERMINAL_RESET_DELAY);
}

fn schedule_terminal_reset_after(app: AppHandle, nonce: SpeechSessionNonce, delay: Duration) {
    let generation = app
        .state::<SpeechRuntimeState>()
        .generation
        .load(Ordering::Acquire);
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || {
        if !speech_delay(&app, delay) {
            return;
        }
        let state = app.state::<SpeechRuntimeState>();
        if let Some(event) = reset_terminal_if_current(&state, nonce, generation) {
            let _commit = match state.commit.lock() {
                Ok(value) => value,
                Err(_) => return,
            };
            if state.shutting_down.load(Ordering::Acquire)
                || state.generation.load(Ordering::Acquire) != generation
            {
                return;
            }
            emit(&app, &event);
        }
    });
}

fn schedule_recording_limit(app: AppHandle, nonce: SpeechSessionNonce, activated_at: Instant) {
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || {
        if !speech_delay(
            &app,
            (activated_at + MAX_RECORDING_DURATION).saturating_duration_since(Instant::now()),
        ) {
            return;
        }
        let state = app.state::<SpeechRuntimeState>();
        let _commit = match state.commit.lock() {
            Ok(value) => value,
            Err(_) => return,
        };
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return;
        }
        let Some((event, capture)) = state.inner.lock().ok().and_then(|mut inner| {
            let event = inner
                .controller
                .stop_for_recording_cap(nonce, state.now())
                .ok()?;
            Some((event, inner.capture.take()?))
        }) else {
            return;
        };
        // As with explicit stop, retain the commit gate through tail closure
        // and Transcribing emission; the audio callback cannot wait on this gate.
        drop(capture.stream);
        handoff_tail(&capture.intake, &capture.tail, &capture.health);
        capture.intake.first_close(InputCloseReason::RecordingCap);
        drop(capture.intake);
        emit(&app, &event);
        schedule_transcription_limit(app.clone(), nonce);
    });
}

/// Capture-health watcher period; it exists only for the duration of a recording.
const CAPTURE_HEALTH_POLL: Duration = Duration::from_millis(25);

fn schedule_capture_health(app: AppHandle, nonce: SpeechSessionNonce) {
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || loop {
        std::thread::sleep(CAPTURE_HEALTH_POLL);
        let state = app.state::<SpeechRuntimeState>();
        let _commit = match state.commit.lock() {
            Ok(value) => value,
            Err(_) => return,
        };
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return;
        }
        let capture = state.inner.lock().ok().and_then(|mut inner| {
            let failure = match inner
                .capture
                .as_ref()
                .and_then(|capture| capture_failure(&capture.health))
            {
                Some(failure) => failure,
                None if inner.controller.status().status == SpeechStatusKind::Recording => {
                    return Some(None);
                }
                None => return None,
            };
            let _ = inner.controller.stop(nonce, state.now());
            let mut event =
                inner
                    .controller
                    .complete_error_code(nonce, state.now(), failure.code())?;
            inner.tag_command_failure(&mut event);
            Some(Some((event, inner.capture.take())))
        });
        let Some(capture) = capture else {
            return;
        };
        let Some((event, capture)) = capture else {
            continue;
        };
        state.invalidate();
        if let Some(capture) = capture {
            capture.intake.first_close(InputCloseReason::SafeFailure);
            drop(capture);
        }
        emit(&app, &event);
        schedule_terminal_reset_for(app.clone(), nonce, &event);
        return;
    });
}

/// Publishes the most recent scalar capture meter away from CPAL's real-time callback.
/// This is intentionally rate-limited and guarded by the active session generation.
fn schedule_voice_level_updates(app: AppHandle, nonce: SpeechSessionNonce) {
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || loop {
        std::thread::sleep(Duration::from_millis(50));
        let state = app.state::<SpeechRuntimeState>();
        if state.shutting_down.load(Ordering::Acquire)
            || state.generation.load(Ordering::Acquire) != nonce.0
        {
            return;
        }
        let level = state.inner.lock().ok().and_then(|inner| {
            (inner.controller.status().status == SpeechStatusKind::Recording)
                .then(|| {
                    inner
                        .capture
                        .as_ref()
                        .map(|capture| capture.meter.load(Ordering::Acquire))
                })
                .flatten()
        });
        let Some(level) = level else {
            return;
        };
        if state.generation.load(Ordering::Acquire) != nonce.0 {
            return;
        }
        let event = SpeechVoiceLevelEvent {
            nonce,
            level: f32::from_bits(level).clamp(0.0, 1.0),
        };
        let _ = app.emit_to(
            crate::shell_windows::SPEECH_INDICATOR_LABEL,
            contracts::events::SPEECH_VOICE_LEVEL,
            event,
        );
    });
}

fn schedule_transcription_limit(app: AppHandle, nonce: SpeechSessionNonce) {
    let delay = {
        let state = app.state::<SpeechRuntimeState>();
        state
            .inner
            .lock()
            .ok()
            .and_then(|inner| {
                inner
                    .controller
                    .remaining_operation_time(nonce, state.now())
            })
            .unwrap_or(Duration::ZERO)
    };
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || {
        if !speech_delay(&app, delay) {
            return;
        }
        let (event, generation) = {
            let state = app.state::<SpeechRuntimeState>();
            let _commit = match state.commit.lock() {
                Ok(value) => value,
                Err(_) => return,
            };
            let event = expire_transcription_and_invalidate(&state, nonce, state.now());
            (event, state.generation.load(Ordering::Acquire))
        };
        if let Some(event) = event {
            let state = app.state::<SpeechRuntimeState>();
            let _commit = match state.commit.lock() {
                Ok(value) => value,
                Err(_) => return,
            };
            if state.shutting_down.load(Ordering::Acquire)
                || state.generation.load(Ordering::Acquire) != generation
            {
                return;
            }
            debug_diagnostic(
                nonce,
                SpeechFailure::Timeout,
                Duration::ZERO,
                TARGET_RATE,
                1,
                0,
                true,
                0.0,
            );
            emit(&app, &event);
            schedule_terminal_reset(app.clone(), nonce);
        }
    });
}

pub(crate) fn shutdown(state: &SpeechRuntimeState) {
    let _delivery = state.delivery.lock().ok();
    let _commit = state.commit.lock().ok();
    state.drain_focus_admission_for_shutdown();
    shutdown_after_commit(state);
}

fn speech_delay(app: &AppHandle, delay: Duration) -> bool {
    let deadline = Instant::now() + delay;
    loop {
        if app
            .state::<SpeechRuntimeState>()
            .shutting_down
            .load(Ordering::Acquire)
        {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

/// Real capture, inference/model tasks and native visibility workers all cross
/// this barrier. A slow WASAPI/ONNX operation retains its original owned worker.
pub(crate) fn stop_and_drain_speech(
    app: &AppHandle,
) -> Result<crate::graceful_exit::DrainReceipt, String> {
    let state = app.state::<SpeechRuntimeState>();
    state.shutting_down.store(true, Ordering::Release);
    // An in-flight model download must not hold exit: it is asked to stop (within ~100 ms) and removes its
    // staging best effort within the exit deadline; leftovers are removed by the next model operation.
    state.request_download_cancel();
    {
        let mut focus = state
            .focus_admission
            .try_lock()
            .map_err(|_| "Speech focus admission busy")?;
        focus.closed = true;
        if focus.in_flight != 0 {
            return Err("Speech focus work still draining".into());
        }
    }
    let capture = {
        let _delivery = state
            .delivery
            .try_lock()
            .map_err(|_| "Speech delivery still draining")?;
        let _commit = state
            .commit
            .try_lock()
            .map_err(|_| "Speech lifecycle still draining")?;
        let mut operation = state
            .model_operation
            .try_lock()
            .map_err(|_| "Speech model work still draining")?;
        operation.epoch = operation
            .epoch
            .checked_add(1)
            .ok_or("Speech model epoch exhausted")?;
        state.generation.fetch_add(1, Ordering::AcqRel);
        let mut inner = state
            .inner
            .try_lock()
            .map_err(|_| "Speech capture still draining")?;
        inner.voice.cancel();
        inner.prepared = None;
        inner.paste_target = None;
        inner.capture.take()
    };
    if let Some(capture) = capture {
        capture.intake.first_close(InputCloseReason::Shutdown);
        // Locked CPAL WASAPI Stream::drop signals and joins its audio thread.
        // Execute that destructor on a retained worker, outside lifecycle locks.
        state.workers.spawn(move || drop(capture))?;
    }
    // Terminal for the pool: wakes workers waiting on a load, blocks new loads and stops the
    // idle task. ONNX teardown of a retired model never runs on the drain path.
    // A model still leased by a worker is discarded by its lease, on that worker, so the
    // worker group's drain below waits for that teardown (bounded by the 3 s drain).
    let retired = state.model_pool.shutdown();
    if !retired.is_empty() {
        let spawned = std::thread::Builder::new()
            .name("jasonshell-speech-model-retire".into())
            .spawn(move || drop(retired));
        if spawned.is_err() {
            // The closure (and the model) was dropped inline; exit still proceeds.
            tracing::warn!("speech model retirement thread could not start");
        }
    }
    state.workers.drain()?;
    state
        .history
        .try_lock()
        .map_err(|_| "Speech history unavailable")?
        .clear();
    // Lazy: an absent indicator is already hidden, and it is never built just to be hidden.
    if let Some(indicator) =
        crate::lazy_windows::hide(app, crate::shell_windows::SPEECH_INDICATOR_LABEL)
    {
        indicator
            .hide()
            .map_err(|_| "Speech indicator retirement failed")?;
        if indicator
            .is_visible()
            .map_err(|_| "Speech indicator state unavailable")?
        {
            return Err("Speech indicator is still visible".into());
        }
    }
    Ok(crate::graceful_exit::DrainReceipt { finished: true })
}

#[cfg(test)]
fn shutdown_with_hook<F>(state: &SpeechRuntimeState, after_commit_locked: F)
where
    F: FnOnce(),
{
    let _delivery = state.delivery.lock().ok();
    let _commit = state.commit.lock().ok();
    after_commit_locked();
    state.drain_focus_admission_for_shutdown();
    shutdown_after_commit(state);
}

fn shutdown_after_commit(state: &SpeechRuntimeState) {
    state.generation.fetch_add(1, Ordering::AcqRel);
    state.shutting_down.store(true, Ordering::Release);
    let capture = state.inner.lock().ok().and_then(|mut inner| {
        inner.voice.cancel();
        inner.paste_target = None;
        inner.prepared = None;
        inner.capture.take()
    });
    if let Some(capture) = capture {
        capture.intake.first_close(InputCloseReason::Shutdown);
        drop(capture);
    }
    if let Ok(mut history) = state.history.lock() {
        history.clear();
    }
}

/// What the `speech-status` feed shows: the latest published transition (kept verbatim, so the mic control
/// still sees the idle reset tagged with its session nonce) and the busy notice of a refused dictation shortcut.
struct StatusFeed {
    last: Option<SpeechStatusEvent>,
    busy_until: Option<Instant>,
}

static STATUS_FEED: Mutex<StatusFeed> = Mutex::new(StatusFeed {
    last: None,
    busy_until: None,
});

fn status_feed() -> std::sync::MutexGuard<'static, StatusFeed> {
    STATUS_FEED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn notify_status(app: &AppHandle) {
    crate::state_feed::notify(app, crate::state_feed::StateTopic::SpeechStatus);
}

/// The `speech-status` payload for one window. The speech indicator alone also sees the busy notice (a
/// refused dictation shortcut while a voice command is listening): the top bar's mic state must never be
/// nudged by it. A finished voice command's own feedback is never replaced by the notice.
pub(crate) fn status_feed_snapshot(
    app: &AppHandle,
    label: &str,
) -> Result<SpeechStatusEvent, String> {
    let (last, busy) = {
        let feed = status_feed();
        (
            feed.last.clone(),
            feed.busy_until.is_some_and(|until| Instant::now() < until),
        )
    };
    let base = match last {
        Some(event) => event,
        None => {
            let current = app
                .state::<SpeechRuntimeState>()
                .inner
                .lock()
                .map(|inner| inner.controller.status())
                .map_err(|_| GENERIC_ERROR.to_owned())?;
            SpeechStatusEvent {
                status: current.status,
                nonce: current.nonce,
                error: None,
                finalization_reason: None,
                command: None,
            }
        }
    };
    Ok(project_status(base, busy, label))
}

/// The per-window projection of a status: only the speech indicator sees the busy notice, and a finished voice
/// command's own feedback is never replaced by it.
fn project_status(mut base: SpeechStatusEvent, busy: bool, label: &str) -> SpeechStatusEvent {
    if busy && label == crate::shell_windows::SPEECH_INDICATOR_LABEL && base.command.is_none() {
        base.command = Some(VoiceFeedback::Busy);
    }
    base
}

/// Starts the busy notice window and shows it to the indicator.
fn begin_busy_notice(app: &AppHandle) {
    status_feed().busy_until = Some(Instant::now() + COMMAND_FEEDBACK_DELAY);
    notify_status(app);
}

/// Ends the notice once its window has passed (a later refusal extends it, so an earlier timer is a no-op).
fn end_busy_notice(app: &AppHandle, cancelled: bool) {
    let ended = {
        let mut feed = status_feed();
        if feed
            .busy_until
            .is_some_and(|until| cancelled || Instant::now() >= until)
        {
            feed.busy_until = None;
            true
        } else {
            false
        }
    };
    if ended {
        notify_status(app);
    }
}

/// Publishes a status transition. Often called with the commit gate held: nothing here blocks (`notify` is
/// O(1); the frame is produced later on the feed's dispatcher), so ordering is commit order.
fn emit(app: &AppHandle, event: &SpeechStatusEvent) {
    // Native window I/O is deferred; this function is often called with the commit gate held.
    let _speech_surface = app.get_webview_window(crate::shell_windows::SPEECH_INDICATOR_LABEL);
    // SpeechStatusKind::Recording is deferred to speech_surface.show(); _ is deferred to speech_surface.hide().
    apply_indicator_visibility(app.clone(), event.clone());
    status_feed().last = Some(event.clone());
    notify_status(app);
    // A transcription ended (copied or failed): its history entry and outcome are final by now.
    if matches!(
        event.status,
        SpeechStatusKind::Copied | SpeechStatusKind::Error
    ) {
        crate::state_feed::notify(app, crate::state_feed::StateTopic::SpeechHistory);
    }
}

/// The `speech-model` feed payload (a disk layout check only, never a load).
pub(crate) fn model_feed_snapshot(app: &AppHandle) -> Result<ModelStatus, String> {
    let state = app.state::<SpeechRuntimeState>();
    model_status(&state, model_on_disk(app))
}

/// Applies a current speech-status visibility decision outside the lifecycle commit gate.
/// No captured speech data is read, emitted, or logged here.
fn apply_indicator_visibility(app: AppHandle, event: SpeechStatusEvent) {
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    // A busy notice (dictation pressed during a voice command) is shown for a moment whatever the status is,
    // then the visibility of whatever the status is by then is applied again.
    let busy_notice = matches!(event.command, Some(VoiceFeedback::Busy));
    if busy_notice {
        let restore_app = app.clone();
        let _ = workers.spawn(move || {
            let completed = speech_delay(&restore_app, COMMAND_FEEDBACK_DELAY);
            // A cancelled delay (shutdown) still ends the notice: it must not outlive its timer.
            end_busy_notice(&restore_app, !completed);
            if !completed {
                return;
            }
            let state = restore_app.state::<SpeechRuntimeState>();
            let Some(current) = state
                .inner
                .lock()
                .ok()
                .map(|inner| inner.controller.status())
            else {
                return;
            };
            apply_indicator_visibility(
                restore_app.clone(),
                SpeechStatusEvent {
                    status: current.status,
                    nonce: current.nonce,
                    error: None,
                    finalization_reason: None,
                    command: None,
                },
            );
        });
    }
    let _ = workers.spawn(move || {
        let state = app.state::<SpeechRuntimeState>();
        if state.shutting_down.load(Ordering::Acquire) {
            return;
        }
        // A show may need a cold window build (about 150-250 ms). Build it before taking the ordering gate
        // so the gate covers only the show/hide itself; best effort, `show` below builds it again if this
        // failed.
        if busy_notice
            || matches!(
                event.status,
                SpeechStatusKind::Recording | SpeechStatusKind::CommandDone
            )
        {
            let _ = tauri::async_runtime::block_on(crate::lazy_windows::prepare(
                &app,
                crate::shell_windows::SPEECH_INDICATOR_LABEL,
            ));
        }
        // Every status plan passes through this gate. It keeps native actions ordered
        // while lifecycle transitions remain free to release `commit` before I/O.
        let Ok(_visibility_order) = state.visibility_order.lock() else {
            tracing::warn!("speech indicator visibility ordering unavailable");
            return;
        };
        let _generation = state.generation.load(Ordering::Acquire);
        let is_current = state.inner.lock().ok().is_some_and(|inner| {
            let current = inner.controller.status();
            current.status == event.status
                && (event.status == SpeechStatusKind::Idle || current.nonce == event.nonce)
        });
        if !is_current {
            return;
        }
        // The indicator is lazy: a show builds it on demand (this is a worker thread, so waiting for its
        // renderer is fine) and a hide of an absent window is a no-op.
        let indicator = LazyIndicator(&app);
        // A finished voice command keeps the (non-activating) indicator up for its feedback line; the terminal
        // reset hides it after about 2.5 s.
        let result = if busy_notice
            || matches!(
                event.status,
                SpeechStatusKind::Recording | SpeechStatusKind::CommandDone
            ) {
            indicator.show()
        } else {
            indicator.hide()
        };
        if let Err(_) = result {
            tracing::warn!("speech indicator visibility update failed");
            return;
        }
        if event.status == SpeechStatusKind::Recording {
            let _generation = state.generation.load(Ordering::Acquire);
            let recording_still_current = state.inner.lock().ok().is_some_and(|inner| {
                let current = inner.controller.status();
                current.status == SpeechStatusKind::Recording && current.nonce == event.nonce
            });
            if !recording_still_current {
                if let Err(_) = indicator.hide() {
                    tracing::warn!("speech indicator stale visibility correction failed");
                }
                // A newer recording may have committed between the stale plan's
                // validation and its compensating hide. Reconcile to that state.
                let current_recording = state.inner.lock().ok().and_then(|inner| {
                    let current = inner.controller.status();
                    (current.status == SpeechStatusKind::Recording).then_some(current)
                });
                if current_recording.is_some() {
                    if let Err(_) = indicator.show() {
                        tracing::warn!("speech indicator recording reconciliation failed");
                    } else {
                        // The terminal plan may have committed while this stale plan
                        // reconciled. Converge before releasing visibility ordering.
                        let terminal_after_reconciliation =
                            state.inner.lock().ok().is_some_and(|inner| {
                                inner.controller.status().status != SpeechStatusKind::Recording
                            });
                        if terminal_after_reconciliation {
                            if let Err(_) = indicator.hide() {
                                tracing::warn!("speech indicator terminal reconciliation failed");
                            }
                        }
                    }
                }
            }
        }
    });
}

/// The lazy speech indicator window as the visibility executor sees it. Worker threads only.
struct LazyIndicator<'a>(&'a AppHandle);

impl LazyIndicator<'_> {
    /// Shows the indicator, building it first when it does not exist: waits for the new window's
    /// renderer (`surface_ready`), so the status it reads from the feed on mount is current when it
    /// appears. A show a hide overtook is not an error.
    fn show(&self) -> Result<(), ()> {
        crate::lazy_windows::open_blocking(
            self.0,
            crate::shell_windows::SPEECH_INDICATOR_LABEL,
            |indicator| {
                // Placement is best effort: an unplaced meter still beats a dictation with no cue.
                let _ = crate::shell_windows::place_speech_indicator(indicator);
                indicator
                    .show()
                    .map_err(|error| crate::ipc::IpcError::internal(error.to_string()))
            },
        )
        .map(|_| ())
        .map_err(|_| ())
    }

    /// Hides the indicator. An absent indicator is already hidden and is never created here.
    fn hide(&self) -> Result<(), ()> {
        crate::lazy_windows::hide_window(self.0, crate::shell_windows::SPEECH_INDICATOR_LABEL)
            .map_err(|_| ())
    }
}

fn emit_speech_toggle(
    app: &AppHandle,
    activation: crate::speech::SpeechHotkeyActivation,
) -> tauri::Result<()> {
    app.emit_to(
        crate::shell_windows::TOP_BAR_LABEL,
        contracts::events::SPEECH_TOGGLE,
        activation,
    )
}

/// The dictation toggle from a native trigger: the Speech hotkey and the CLI `speech toggle`. The paste target
/// is captured here, on the caller's thread, before UI delivery can change focus (from the CLI that is the
/// terminal that ran the command).
pub(crate) fn toggle_dictation_from_native(app: &AppHandle) -> Result<(), &'static str> {
    use crate::speech::SpeechHotkeyActivation;
    let state = app.state::<SpeechRuntimeState>();
    let Some(activation) = state.prepare_speech_paste_target() else {
        if let Some(event) = state.command_mode_busy_event() {
            // Visible feedback: dictation is refused while a voice command is listening or being matched.
            begin_busy_notice(app);
            apply_indicator_visibility(app.clone(), event);
            return Err("voice command mode is active");
        }
        return Err("speech is busy or unavailable");
    };
    if emit_speech_toggle(app, activation).is_err() {
        if let SpeechHotkeyActivation::Start { reservation_id, .. } = activation {
            state.cancel_speech_preparation(reservation_id);
        }
        return Err("the speech request could not be delivered");
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VoiceToggle {
    /// Command mode started; the top bar starts the capture.
    Listening,
    /// Command mode stopped listening; the transcript is being matched.
    Stopping,
    Busy(&'static str),
    Unavailable(&'static str),
}

/// Toggles voice command mode (user-set hotkey, CLI `voice`). The machine decides; a capture starts only through
/// the same top-bar `start_speech_capture` call dictation uses, with a native-created command reservation.
pub(crate) fn toggle_voice_command(app: &AppHandle) -> VoiceToggle {
    use crate::speech::SpeechHotkeyActivation;
    use crate::voice_command::ToggleOutcome;
    let state = app.state::<SpeechRuntimeState>();
    if state.shutting_down.load(Ordering::Acquire) {
        return VoiceToggle::Unavailable("JasonShell is exiting");
    }
    enum Next {
        Start { reservation_id: u64, session: u64 },
        Stop(SpeechSessionNonce),
        Busy(&'static str),
    }
    let next = {
        let Ok(mut inner) = state.inner.lock() else {
            return VoiceToggle::Unavailable("speech is unavailable");
        };
        let status = inner.controller.status();
        let dictation_busy = inner.capture.is_some() || status.status != SpeechStatusKind::Idle;
        match inner.voice.toggle(Instant::now(), dictation_busy) {
            ToggleOutcome::StartCapture { session } => {
                inner.next_reservation = inner.next_reservation.wrapping_add(1);
                let reservation_id = inner.next_reservation;
                inner.paste_target = None;
                inner.prepared = Some(PreparedPasteTarget {
                    reservation_id,
                    target: None,
                    prepared_at: Instant::now(),
                    intent: SpeechIntent::Command,
                });
                Next::Start {
                    reservation_id,
                    session,
                }
            }
            ToggleOutcome::StopCapture => match (status.status, status.nonce) {
                (SpeechStatusKind::Recording, Some(nonce)) => Next::Stop(nonce),
                _ => {
                    // Still starting: nothing to stop yet, so the attempt is abandoned.
                    inner.voice.fail();
                    inner.prepared = None;
                    Next::Busy("voice command is still starting")
                }
            },
            ToggleOutcome::RefusedBusy => Next::Busy("speech is busy"),
        }
    };
    match next {
        Next::Busy(message) => VoiceToggle::Busy(message),
        Next::Stop(nonce) => {
            if emit_speech_toggle(app, SpeechHotkeyActivation::Stop { nonce }).is_err() {
                return VoiceToggle::Unavailable("the speech request could not be delivered");
            }
            VoiceToggle::Stopping
        }
        Next::Start {
            reservation_id,
            session,
        } => {
            let activation = SpeechHotkeyActivation::Start {
                reservation_id,
                intent: SpeechIntent::Command,
            };
            if emit_speech_toggle(app, activation).is_err() {
                state.cancel_speech_preparation(reservation_id);
                if let Ok(mut inner) = state.inner.lock() {
                    inner.voice.fail();
                }
                return VoiceToggle::Unavailable("the speech request could not be delivered");
            }
            schedule_voice_command_poll(app.clone(), session);
            VoiceToggle::Listening
        }
    }
}

/// Enforces the 10 s listening cap and the 20 s transcript deadline of one command session. It never kills a
/// thread: it reads the machine every 100 ms and ends when the session does.
fn schedule_voice_command_poll(app: AppHandle, session: u64) {
    use crate::voice_command::Timeout;
    let workers = app.state::<SpeechRuntimeState>().workers.clone();
    let _ = workers.spawn(move || {
        while speech_delay(&app, Duration::from_millis(100)) {
            let state = app.state::<SpeechRuntimeState>();
            let (timeout, status) = {
                let Ok(mut inner) = state.inner.lock() else {
                    return;
                };
                if inner.voice.session() != session || inner.voice.state() == VoiceState::Idle {
                    return;
                }
                (inner.voice.poll(Instant::now()), inner.controller.status())
            };
            match (timeout, status.nonce) {
                (None, _) => {}
                (Some(Timeout::ListenCap), Some(nonce))
                    if status.status == SpeechStatusKind::Recording =>
                {
                    let activation = crate::speech::SpeechHotkeyActivation::Stop { nonce };
                    if emit_speech_toggle(&app, activation).is_err() {
                        recover_failed_stop_with(&app, &state, nonce, SpeechFailure::StateRace);
                        return;
                    }
                }
                (Some(Timeout::ListenCap), _) => {
                    // The capture never started (the top bar refused or failed): nothing is recording.
                    if let Ok(mut inner) = state.inner.lock() {
                        inner.voice.fail();
                        inner.prepared = None;
                    }
                    return;
                }
                (Some(Timeout::TranscribeDeadline), Some(nonce)) => {
                    recover_failed_stop_with(&app, &state, nonce, SpeechFailure::Timeout);
                    return;
                }
                (Some(Timeout::TranscribeDeadline), None) => return,
            }
        }
    });
}

/// Session lock, disconnect or suspend: a listening or processing command session is discarded (its capture is
/// closed and its late transcript can never run). A no-op unless command mode is active.
pub(crate) fn cancel_voice_command(app: &AppHandle) {
    let state = app.state::<SpeechRuntimeState>();
    let (active, status) = {
        let Ok(mut inner) = state.inner.lock() else {
            return;
        };
        let status = inner.controller.status();
        let active = inner.voice.cancel();
        if active
            && inner
                .prepared
                .as_ref()
                .is_some_and(|prepared| prepared.intent == SpeechIntent::Command)
        {
            inner.prepared = None;
        }
        (active, status)
    };
    let Some(nonce) = status.nonce.filter(|_| active) else {
        return;
    };
    if !fail_recording_session(app, nonce, SpeechFailure::StateRace) {
        recover_failed_stop_with(app, &state, nonce, SpeechFailure::StateRace);
    }
}

/// Coarse state for `status`: (speech, voiceCommand). No transcript, nonce or device detail.
pub(crate) fn coarse_status(app: &AppHandle) -> (&'static str, &'static str) {
    let state = app.state::<SpeechRuntimeState>();
    let Ok(inner) = state.inner.lock() else {
        return ("unknown", "unknown");
    };
    let speech = match inner.controller.status().status {
        SpeechStatusKind::Idle => "idle",
        SpeechStatusKind::Recording => "recording",
        SpeechStatusKind::Transcribing => "transcribing",
        SpeechStatusKind::Copied | SpeechStatusKind::CommandDone => "done",
        SpeechStatusKind::Error => "error",
    };
    let voice = match inner.voice.state() {
        VoiceState::Idle => "idle",
        VoiceState::Listening { .. } => "listening",
        VoiceState::Transcribing { .. } => "transcribing",
    };
    (speech, voice)
}

fn resolve_model_resource(app: &AppHandle) -> Result<(PathBuf, &'static str), String> {
    if let Ok(data) = app.path().app_local_data_dir() {
        if let Some(path) = crate::speech_model_install::resolve_installed_model(&data) {
            return Ok((path, "installed"));
        }
    }
    let bundled = app
        .path()
        .resolve(MODEL_RESOURCE, tauri::path::BaseDirectory::Resource)
        .map_err(|_| GENERIC_ERROR.to_string())?;
    crate::speech_model::validate_parakeet_tdt_layout(&bundled)
        .map_err(|_| GENERIC_ERROR.to_string())?;
    Ok((bundled, "bundled"))
}

type CaptureStreamParts = (
    Stream,
    Arc<OnceLock<Arc<BoundedIntake>>>,
    Arc<Mutex<Vec<f32>>>,
    u32,
    u16,
    Arc<CaptureHealth>,
    Arc<AtomicU32>,
);

fn create_capture_stream() -> Result<CaptureStreamParts, ()> {
    let device = cpal::default_host().default_input_device().ok_or(())?;
    let supported = device.default_input_config().map_err(|_| ())?;
    let config: StreamConfig = supported.config();
    let sample_rate = config.sample_rate;
    let channels = config.channels;
    let intake = Arc::new(OnceLock::new());
    let tail = Arc::new(Mutex::new(Vec::with_capacity(SEGMENT_SAMPLES)));
    let health = Arc::new(CaptureHealth::default());
    let meter = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => {
            build_stream::<f32>(&device, &config, &intake, &tail, &health, &meter, |v| v)
        }
        SampleFormat::I16 => {
            build_stream::<i16>(&device, &config, &intake, &tail, &health, &meter, |v| {
                v as f32 / i16::MAX as f32
            })
        }
        SampleFormat::U16 => {
            build_stream::<u16>(&device, &config, &intake, &tail, &health, &meter, |v| {
                (v as f32 / u16::MAX as f32) * 2.0 - 1.0
            })
        }
        _ => return Err(()),
    }?;
    Ok((stream, intake, tail, sample_rate, channels, health, meter))
}

fn capture_start_error_code() -> String {
    SpeechFailure::CaptureStreamError.code().to_owned()
}

fn report_capture_start_failure() {
    debug_diagnostic(
        SpeechSessionNonce(0),
        SpeechFailure::CaptureStreamError,
        Duration::ZERO,
        0,
        0,
        0,
        true,
        0.0,
    );
}

fn build_stream<T: cpal::SizedSample + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    intake: &Arc<OnceLock<Arc<BoundedIntake>>>,
    tail: &Arc<Mutex<Vec<f32>>>,
    health: &Arc<CaptureHealth>,
    meter: &Arc<AtomicU32>,
    convert: fn(T) -> f32,
) -> Result<Stream, ()> {
    let target = Arc::clone(intake);
    let callback_health = Arc::clone(health);
    let error_health = Arc::clone(health);
    let channels = config.channels as usize;
    let source_rate = config.sample_rate as u64;
    let mut phase = 0_u64;
    let callback_tail = Arc::clone(tail);
    let callback_meter = Arc::clone(meter);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let Some(intake) = target.get() else {
                    callback_health
                        .callback_drops
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Ok(mut segment) = callback_tail.try_lock() else {
                    callback_health
                        .callback_drops
                        .fetch_add(1, Ordering::Release);
                    return;
                };
                let mut peak = 0.0_f32;
                for frame in data.chunks_exact(channels) {
                    let mono = frame.iter().copied().map(convert).sum::<f32>() / channels as f32;
                    peak = peak.max(mono.abs());
                    phase += TARGET_RATE as u64;
                    while phase >= source_rate {
                        phase -= source_rate;
                        segment.push(mono);
                        if segment.len() == SEGMENT_SAMPLES {
                            let ready = std::mem::replace(
                                &mut *segment,
                                Vec::with_capacity(SEGMENT_SAMPLES),
                            );
                            match intake.try_send_now(ready.into_boxed_slice()) {
                                IntakeResult::Accepted => {}
                                IntakeResult::Rejected(InputCloseReason::RecordingCap) => return,
                                IntakeResult::Rejected(_) | IntakeResult::QueueFull => {
                                    callback_health
                                        .callback_drops
                                        .fetch_add(1, Ordering::Release);
                                    return;
                                }
                            }
                        }
                    }
                }
                let level = if peak.is_finite() {
                    peak.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                callback_meter.store(level.to_bits(), Ordering::Release);
            },
            move |_| error_health.stream_error.store(true, Ordering::Release),
            None,
        )
        .map_err(|_| ())
}

fn handoff_tail(intake: &BoundedIntake, tail: &Mutex<Vec<f32>>, health: &CaptureHealth) {
    let Ok(mut tail) = tail.lock() else {
        health.callback_drops.fetch_add(1, Ordering::Release);
        return;
    };
    if tail.is_empty() {
        return;
    }
    let mut samples = std::mem::replace(&mut *tail, Vec::with_capacity(SEGMENT_SAMPLES));
    if let Some(deadline) = intake.activation_deadline() {
        let now = Instant::now();
        if now >= deadline {
            let tail_duration = Duration::from_secs_f64(samples.len() as f64 / TARGET_RATE as f64);
            let started_at = now.checked_sub(tail_duration).unwrap_or(now);
            let samples_before_deadline = deadline
                .saturating_duration_since(started_at)
                .as_secs_f64()
                .mul_add(TARGET_RATE as f64, 0.0)
                as usize;
            samples.truncate(samples_before_deadline.min(samples.len()));
        }
    }
    if samples.is_empty() {
        return;
    }
    if !matches!(
        intake.try_send_tail(samples.into_boxed_slice()),
        IntakeResult::Accepted
    ) {
        health.callback_drops.fetch_add(1, Ordering::Release);
    }
}

fn capture_failure(health: &CaptureHealth) -> Option<SpeechFailure> {
    if health.stream_error.load(Ordering::Acquire) {
        Some(SpeechFailure::CaptureStreamError)
    } else if health.callback_drops.load(Ordering::Acquire) > 0 {
        Some(SpeechFailure::CaptureCallbackLoss)
    } else {
        None
    }
}

fn validate_audio(audio: &[f32]) -> Result<(), SpeechFailure> {
    if audio.is_empty() {
        Err(SpeechFailure::CaptureEmpty)
    } else if audio.len() < MIN_CAPTURE_SAMPLES {
        Err(SpeechFailure::CaptureShort)
    } else if audio.iter().any(|sample| !sample.is_finite()) {
        Err(SpeechFailure::AsrInputInvalid)
    } else {
        Ok(())
    }
}

#[cfg(debug_assertions)]
fn debug_diagnostic(
    nonce: SpeechSessionNonce,
    failure: SpeechFailure,
    elapsed: Duration,
    source_rate: u32,
    channels: u16,
    samples: usize,
    finite: bool,
    peak: f32,
) {
    let bucket = if peak < 0.01 {
        "quiet"
    } else if peak < 0.9 {
        "normal"
    } else {
        "high"
    };
    tracing::debug!(
        "speech_diag code={} stage={} nonce={} duration_ms={} source_rate={} channels={} samples={} finite={} peak={}",
        failure.code(), failure.code().split('-').next().unwrap_or("state"), nonce.0,
        elapsed.as_millis(), source_rate, channels, samples, finite, bucket
    );
}

#[cfg(not(debug_assertions))]
fn debug_diagnostic(
    _: SpeechSessionNonce,
    _: SpeechFailure,
    _: Duration,
    _: u32,
    _: u16,
    _: usize,
    _: bool,
    _: f32,
) {
}

#[cfg(test)]
fn resample_to_mono_16k(input: &[f32], source_rate: u32, channels: u16) -> Vec<f32> {
    if input.is_empty() || source_rate == 0 || channels == 0 {
        return Vec::new();
    }
    let channels = channels as usize;
    let mono: Vec<f32> = input
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    if source_rate == TARGET_RATE {
        return mono;
    }
    let output_len = mono.len().saturating_mul(TARGET_RATE as usize) / source_rate as usize;
    (0..output_len)
        .map(|index| {
            let position = index as f64 * source_rate as f64 / TARGET_RATE as f64;
            let left = position.floor() as usize;
            let right = (left + 1).min(mono.len() - 1);
            mono[left] + (mono[right] - mono[left]) * (position - left as f64) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::MAX_SPEECH_OPERATION_DURATION;

    #[test]
    fn capture_health_poll_is_relaxed_but_still_prompt() {
        // Runs only while recording; a dead device is reported within a frame or two.
        assert!(CAPTURE_HEALTH_POLL >= Duration::from_millis(25));
        assert!(CAPTURE_HEALTH_POLL <= Duration::from_millis(50));
    }

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/speech_model_folder_runtime.rs"
    ));

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/speech_model_download_runtime.rs"
    ));

    #[test]
    fn pre_model_buffer_keeps_every_segment_in_order_and_is_bounded_by_the_recording_cap() {
        let mut window = StreamingWindow::default();
        let segments = MAX_BUFFERED_SAMPLES / SEGMENT_SAMPLES;
        for index in 0..segments {
            let marker = index as f32;
            window
                .accept(vec![marker; SEGMENT_SAMPLES].into_boxed_slice())
                .expect("a full recording fits while the model loads");
        }
        assert_eq!(window.sample_count, segments * SEGMENT_SAMPLES);
        assert!(
            window
                .accept(vec![0.0; SEGMENT_SAMPLES * 4].into_boxed_slice())
                .is_err(),
            "audio beyond the recording cap is refused, never silently dropped or unbounded"
        );
        assert_eq!(
            window.sample_count,
            segments * SEGMENT_SAMPLES,
            "refusal changes nothing"
        );
        window.flush_tail();
        assert!(window.backlog.is_empty() && window.backlog_samples == 0);
        let order: Vec<f32> = window.pending.iter().map(|segment| segment[0]).collect();
        assert_eq!(
            order,
            (0..segments).map(|index| index as f32).collect::<Vec<_>>()
        );
        assert_eq!(window.new_segments, segments);
    }

    #[test]
    fn model_status_reports_unloaded_from_disk_layout_without_loading() {
        let state = SpeechRuntimeState::default();
        assert_eq!(
            model_status(&state, Some("installed")).unwrap().state,
            "unloaded"
        );
        assert_eq!(
            model_status(&state, Some("installed")).unwrap().source,
            Some("installed")
        );
        assert_eq!(model_status(&state, None).unwrap().state, "missing");
        assert_eq!(
            state.model_pool.state(),
            PoolState::NotLoaded,
            "status never loads"
        );
        state.model_operation.lock().unwrap().importing = true;
        assert_eq!(
            model_status(&state, Some("installed")).unwrap().state,
            "loading"
        );
    }

    fn guarded_load(
        state: &Arc<SpeechRuntimeState>,
    ) -> LoadGuard<impl FnOnce(LoadTicket, LoadResult)> {
        let LoadDecision::Start(ticket) = state.model_pool.begin_load() else {
            panic!("fresh pool starts a load");
        };
        let shared = Arc::clone(state);
        LoadGuard::new(ticket, move |ticket, loaded| {
            finish_model_load(&shared, ticket, 0, Some("installed"), loaded)
        })
    }

    #[test]
    fn loader_panic_or_discarded_task_becomes_a_retryable_failure_not_a_stuck_loading_state() {
        let state = Arc::new(SpeechRuntimeState::default());
        let guard = guarded_load(&state);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = guard;
            panic!("loader panic");
        }));
        assert!(panicked.is_err());
        assert_eq!(
            state.model_pool.state(),
            PoolState::Failed(FailureKind::Failed)
        );
        assert_eq!(
            model_status(&state, Some("installed")).unwrap().state,
            "error"
        );
        // A task that never ran drops its closure, and with it the guard.
        assert!(matches!(
            state.model_pool.begin_load(),
            LoadDecision::Start(_)
        ));
        let discarded_state = Arc::new(SpeechRuntimeState::default());
        let discarded = guarded_load(&discarded_state);
        assert_eq!(discarded_state.model_pool.state(), PoolState::Loading);
        drop(discarded);
        assert_eq!(
            discarded_state.model_pool.state(),
            PoolState::Failed(FailureKind::Failed),
            "a discarded load task must not leave the pool Loading"
        );
    }

    #[test]
    fn finished_guard_publishes_once_and_a_failed_load_is_retried() {
        let state = Arc::new(SpeechRuntimeState::default());
        guarded_load(&state).finish(Err(FailureKind::Missing));
        assert_eq!(
            state.model_pool.state(),
            PoolState::Failed(FailureKind::Missing)
        );
        assert_eq!(
            model_status(&state, Some("installed")).unwrap().state,
            "unloaded"
        );
        assert_eq!(model_status(&state, None).unwrap().state, "missing");
        assert!(matches!(
            state.model_pool.begin_load(),
            LoadDecision::Start(_)
        ));
    }

    #[test]
    fn import_admission_refuses_busy_states_and_allows_idle() {
        use SpeechStatusKind::{Idle, Recording, Transcribing};
        let idle = (false, false, PoolState::Ready, false, Idle);
        let admit = |(a, b, c, d, e): (bool, bool, PoolState, bool, SpeechStatusKind)| {
            import_admission(a, b, c, d, e)
        };
        assert!(admit(idle));
        assert!(admit((false, false, PoolState::NotLoaded, false, Idle)));
        assert!(!admit((true, idle.1, idle.2, idle.3, Idle)));
        assert!(!admit((false, true, idle.2, idle.3, Idle)));
        assert!(!admit((false, false, PoolState::InUse, false, Idle)));
        assert!(!admit((false, false, PoolState::Ready, true, Idle)));
        assert!(!admit((false, false, PoolState::Ready, false, Recording)));
        assert!(!admit((
            false,
            false,
            PoolState::Ready,
            false,
            Transcribing
        )));
    }

    #[test]
    fn failed_load_reports_error_or_missing_and_is_retryable_by_the_next_use() {
        let state = SpeechRuntimeState::default();
        let LoadDecision::Start(ticket) = state.model_pool.begin_load() else {
            panic!("first use starts the load");
        };
        finish_model_load(
            &state,
            ticket,
            0,
            Some("installed"),
            Err(FailureKind::Failed),
        );
        let status = model_status(&state, Some("installed")).unwrap();
        assert_eq!(status.state, "error");
        assert!(
            status.error.is_some(),
            "a failed load publishes a safe message"
        );
        let LoadDecision::Start(ticket) = state.model_pool.begin_load() else {
            panic!("a failed load is retried on the next use");
        };
        finish_model_load(&state, ticket, 0, None, Err(FailureKind::Missing));
        let status = model_status(&state, None).unwrap();
        assert_eq!(status.state, "missing");
        assert!(status.error.is_none());
    }

    #[test]
    fn focus_lease_shutdown_waits_for_admitted_focus_and_rejects_late_admission() {
        let state = Arc::new(SpeechRuntimeState::default());
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().unwrap();
            inner.controller.start(Duration::ZERO).unwrap();
            inner.controller.stop(nonce, state.now()).unwrap();
        }
        state.generation.store(nonce.0, Ordering::Release);
        let lease = state
            .admit_focus(nonce)
            .expect("focus admitted before shutdown");
        let (draining_tx, draining_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let other = Arc::clone(&state);
        let shutdown = std::thread::spawn(move || {
            shutdown_with_hook(&other, || {
                draining_tx.send(()).unwrap();
            });
            done_tx.send(()).unwrap();
        });
        draining_rx.recv().unwrap();
        // Wait until shutdown has closed admission, not for a scheduling timeout.
        while !state.focus_admission.lock().unwrap().closed {
            std::thread::yield_now();
        }
        assert!(state.admit_focus(nonce).is_none());
        assert!(done_rx.try_recv().is_err());
        drop(lease);
        done_rx.recv().unwrap();
        shutdown.join().unwrap();
    }

    #[test]
    fn delayed_stop_payload_retains_original_nonce() {
        let state = SpeechRuntimeState::default();
        {
            let mut inner = state.inner.lock().unwrap();
            inner.controller.start(Duration::ZERO).unwrap();
        }
        assert_eq!(
            state.prepare_speech_paste_target(),
            Some(crate::speech::SpeechHotkeyActivation::Stop {
                nonce: SpeechSessionNonce(1)
            })
        );
        {
            let mut inner = state.inner.lock().unwrap();
            inner
                .controller
                .stop(SpeechSessionNonce(1), state.now())
                .unwrap();
        }
        assert!(state.prepare_speech_paste_target().is_none());
    }

    #[test]
    fn cancelled_hotkey_cannot_clear_replacement_reservation() {
        let state = SpeechRuntimeState::default();
        state.inner.lock().unwrap().prepared = Some(PreparedPasteTarget {
            reservation_id: 22,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        state.cancel_speech_preparation(21);
        assert_eq!(
            state
                .inner
                .lock()
                .unwrap()
                .prepared
                .as_ref()
                .unwrap()
                .reservation_id,
            22
        );
        state.cancel_speech_preparation(22);
        assert!(state.inner.lock().unwrap().prepared.is_none());
    }

    #[test]
    fn shutdown_and_stale_generation_prevent_focus_preparation() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().unwrap();
            inner.controller.start(Duration::ZERO).unwrap();
            inner.controller.stop(nonce, state.now()).unwrap();
        }
        state.generation.store(1, Ordering::Release);
        assert!(state.can_prepare_focus(nonce));
        state.generation.store(2, Ordering::Release);
        assert!(!state.can_prepare_focus(nonce));
        state.generation.store(1, Ordering::Release);
        state.shutting_down.store(true, Ordering::Release);
        assert!(!state.can_prepare_focus(nonce));
    }

    #[test]
    fn start_reservation_requires_exact_unexpired_id() {
        let mut inner = SpeechRuntimeState::default().inner.into_inner().unwrap();
        inner.prepared = Some(PreparedPasteTarget {
            reservation_id: 17,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        assert!(inner.matches_prepared_request(StartSpeechCaptureRequest {
            reservation_id: 17,
            intent: SpeechIntent::Dictation
        }));
        assert!(!inner.matches_prepared_request(StartSpeechCaptureRequest {
            reservation_id: 16,
            intent: SpeechIntent::Dictation
        }));
        inner.prepared.as_mut().unwrap().prepared_at = Instant::now() - Duration::from_secs(3);
        assert!(!inner.matches_prepared_request(StartSpeechCaptureRequest {
            reservation_id: 17,
            intent: SpeechIntent::Dictation
        }));
    }

    #[test]
    fn duplicate_pending_hotkey_does_not_replace_reservation() {
        let state = SpeechRuntimeState::default();
        let mut inner = state.inner.lock().unwrap();
        inner.prepared = Some(PreparedPasteTarget {
            reservation_id: 42,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        drop(inner);
        assert!(state.prepare_speech_paste_target().is_none());
        assert_eq!(
            state
                .inner
                .lock()
                .unwrap()
                .prepared
                .as_ref()
                .unwrap()
                .reservation_id,
            42
        );
    }

    #[test]
    fn only_matching_nonce_takes_session_target_and_manual_reservation_replaces_stale() {
        let mut inner = SpeechRuntimeState::default().inner.into_inner().unwrap();
        inner.paste_target = Some(SessionPasteTarget {
            nonce: SpeechSessionNonce(7),
            target: None,
        });
        assert!(inner.take_session_target(SpeechSessionNonce(6)).is_none());
        assert!(inner.take_session_target(SpeechSessionNonce(7)).is_some());
        inner.prepared = Some(PreparedPasteTarget {
            reservation_id: 1,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        inner.next_reservation = 1;
        inner.next_reservation += 1;
        inner.prepared = Some(PreparedPasteTarget {
            reservation_id: inner.next_reservation,
            target: None,
            prepared_at: Instant::now(),
            intent: SpeechIntent::Dictation,
        });
        assert_eq!(inner.prepared.as_ref().unwrap().reservation_id, 2);
    }

    #[test]
    fn clipboard_publisher_does_not_hold_final_input_delivery_gate() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().unwrap();
            inner.controller.start(Duration::ZERO).unwrap();
            inner
                .controller
                .stop(nonce, Duration::from_secs(1))
                .unwrap();
        }
        state.generation.store(1, Ordering::Release);
        publish_recorded_if_current(
            &state,
            nonce,
            "synthetic",
            || Duration::from_secs(2),
            || {
                assert!(state.delivery.try_lock().is_ok());
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn retained_history_nonce_copies_exact_transcript() {
        let state = SpeechRuntimeState::default();
        insert_history_attempt(&state, SpeechSessionNonce(7), "exact Unicode 🦀")
            .expect("history insert");
        let mut published = None;

        copy_retained_history_transcript(
            &state,
            CopySpeechHistoryTranscriptRequest {
                nonce: SpeechSessionNonce(7),
            },
            |text| {
                published = Some(text.to_owned());
                Ok(())
            },
        )
        .expect("retained entry should copy");

        assert_eq!(published.as_deref(), Some("exact Unicode 🦀"));
    }

    #[test]
    fn unknown_history_nonce_fails_closed_without_clipboard_change() {
        let state = SpeechRuntimeState::default();
        insert_history_attempt(&state, SpeechSessionNonce(7), "retained secret")
            .expect("history insert");
        let clipboard = "existing clipboard".to_owned();

        let result = copy_retained_history_transcript(
            &state,
            CopySpeechHistoryTranscriptRequest {
                nonce: SpeechSessionNonce(99),
            },
            |_| panic!("unknown nonce must not invoke clipboard publisher"),
        );

        assert_eq!(result, Err(GENERIC_ERROR.to_owned()));
        assert_eq!(clipboard, "existing clipboard");
    }
    #[test]
    fn safe_failure_codes_are_stable_and_contain_no_raw_detail() {
        for failure in [
            SpeechFailure::CaptureStreamError,
            SpeechFailure::CaptureEmpty,
            SpeechFailure::CaptureShort,
            SpeechFailure::ModelLoadFailed,
            SpeechFailure::AsrInputInvalid,
            SpeechFailure::AsrFailed,
            SpeechFailure::TranscriptEmpty,
            SpeechFailure::Clipboard(crate::speech_clipboard::ClipboardFailure::QueueFull),
            SpeechFailure::Timeout,
            SpeechFailure::StateRace,
        ] {
            let code = failure.code();
            assert!(code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-'));
            assert!(!code.contains(' '));
        }
    }

    #[test]
    fn history_is_newest_first_and_keeps_five_entries() {
        let state = SpeechRuntimeState::default();
        for nonce in 1..=6 {
            record_clipboard_attempt(&state, SpeechSessionNonce(nonce), "synthetic", |_| Ok(()))
                .expect("synthetic publish");
        }
        let history = state.history.lock().expect("history");
        assert_eq!(history.len(), 5);
        assert_eq!(
            history.front().map(|entry| entry.nonce),
            Some(SpeechSessionNonce(6))
        );
        assert_eq!(
            history.back().map(|entry| entry.nonce),
            Some(SpeechSessionNonce(2))
        );
    }

    #[test]
    fn transcript_is_stored_before_clipboard_failure_and_outcome_is_updated() {
        let state = SpeechRuntimeState::default();
        let result = record_clipboard_attempt(&state, SpeechSessionNonce(9), "hello", |inserted| {
            assert_eq!(inserted.transcript, "hello");
            assert!(inserted.outcome.is_empty());
            Err(crate::speech_clipboard::ClipboardFailure::QueueFull)
        });
        assert_eq!(
            result,
            Err(crate::speech_clipboard::ClipboardFailure::QueueFull)
        );
        let history = state.history.lock().expect("history");
        assert_eq!(history[0].transcript, "hello");
        assert_eq!(history[0].outcome, "clipboard-queue-full");
    }

    #[test]
    fn retained_transcript_is_utf8_safe_and_byte_bounded() {
        let text = "😀".repeat(MAX_SPEECH_HISTORY_TRANSCRIPT_BYTES);
        let bounded = bounded_transcript(&text);
        assert!(bounded.len() <= MAX_SPEECH_HISTORY_TRANSCRIPT_BYTES);
        assert!(bounded.is_char_boundary(bounded.len()));
    }

    #[test]
    fn capture_start_failure_uses_the_public_capture_code() {
        assert_eq!(capture_start_error_code(), "capture-stream-error");
    }

    #[test]
    fn captured_audio_validation_maps_distinct_failures() {
        assert_eq!(validate_audio(&[]), Err(SpeechFailure::CaptureEmpty));
        assert_eq!(
            validate_audio(&[0.0; 100]),
            Err(SpeechFailure::CaptureShort)
        );
        let mut invalid = vec![0.0; MIN_CAPTURE_SAMPLES];
        invalid[2] = f32::NAN;
        assert_eq!(
            validate_audio(&invalid),
            Err(SpeechFailure::AsrInputInvalid)
        );
        assert!(validate_audio(&vec![0.0; MIN_CAPTURE_SAMPLES]).is_ok());
    }

    #[test]
    fn capture_health_prioritizes_stream_error_then_callback_loss() {
        let health = CaptureHealth::default();
        health.callback_drops.store(1, Ordering::Release);
        assert_eq!(
            capture_failure(&health),
            Some(SpeechFailure::CaptureCallbackLoss)
        );
        health.stream_error.store(true, Ordering::Release);
        assert_eq!(
            capture_failure(&health),
            Some(SpeechFailure::CaptureStreamError)
        );
    }

    #[test]
    #[ignore = "loads multi-gigabyte packaged model; run explicitly on release-validation host"]
    fn packaged_model_completes_asr_stage_with_generated_audio() {
        let model_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/speech-models/parakeet-tdt-0.6b-v2-int8");
        let mut model = crate::speech_model::load_parakeet_tdt(&model_path)
            .expect("packaged model should load");
        let audio = vec![0.0; TARGET_RATE as usize];
        model
            .transcribe_samples(audio, TARGET_RATE, 1, None)
            .expect("generated non-sensitive audio should complete ASR stage");
    }
    #[test]
    fn downmixes_and_resamples() {
        let output = resample_to_mono_16k(&[1.0, -1.0, 0.5, 0.5], 32_000, 2);
        assert_eq!(output, vec![0.0]);
    }
    #[test]
    fn rejects_invalid_audio_metadata() {
        assert!(resample_to_mono_16k(&[1.0], 0, 1).is_empty());
        assert!(resample_to_mono_16k(&[1.0], 16_000, 0).is_empty());
    }
    #[test]
    fn preserves_sixteen_khz_mono() {
        assert_eq!(
            resample_to_mono_16k(&[0.25, -0.5], 16_000, 1),
            vec![0.25, -0.5]
        );
    }

    #[test]
    fn shutdown_waits_for_commit_gate_before_invalidating() {
        let state = Arc::new(SpeechRuntimeState::default());
        state.generation.store(7, Ordering::Release);
        let commit = state.commit.lock().expect("commit gate should lock");
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_state = Arc::clone(&state);
        let shutdown = std::thread::spawn(move || {
            shutdown_with_hook(&worker_state, || {
                locked_tx.send(()).expect("signal lock");
                release_rx.recv().expect("release shutdown");
            })
        });

        assert!(!state.shutting_down.load(Ordering::Acquire));
        assert_eq!(state.generation.load(Ordering::Acquire), 7);
        drop(commit);
        locked_rx
            .recv()
            .expect("shutdown should acquire commit gate");
        assert!(!state.shutting_down.load(Ordering::Acquire));
        assert_eq!(state.generation.load(Ordering::Acquire), 7);
        release_tx.send(()).expect("release shutdown");
        shutdown.join().expect("shutdown should finish");
        assert!(state.shutting_down.load(Ordering::Acquire));
        assert_ne!(state.generation.load(Ordering::Acquire), 7);
    }

    #[test]
    fn shutdown_can_invalidate_authorized_publisher_while_native_publish_is_in_flight() {
        let state = Arc::new(SpeechRuntimeState::default());
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::from_secs(30))
                .expect("stop should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);
        let (authorized_tx, authorized_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let publisher_calls = Arc::new(AtomicU64::new(0));
        let worker_state = Arc::clone(&state);
        let worker_calls = Arc::clone(&publisher_calls);
        let worker = std::thread::spawn(move || {
            publish_recorded_if_current(
                &worker_state,
                nonce,
                "synthetic",
                || MAX_SPEECH_OPERATION_DURATION - Duration::from_nanos(1),
                || {
                    authorized_tx.send(()).expect("signal authorization");
                    release_rx.recv().expect("release publisher");
                    worker_calls.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                },
            )
        });
        authorized_rx
            .recv()
            .expect("publisher should reach authorization");

        let shutdown_state = Arc::clone(&state);
        let (shutdown_locked_tx, shutdown_locked_rx) = std::sync::mpsc::channel();
        let shutdown_thread = std::thread::spawn(move || {
            shutdown_with_hook(&shutdown_state, || {
                shutdown_locked_tx.send(()).expect("signal shutdown lock")
            })
        });
        assert!(!state.shutting_down.load(Ordering::Acquire));

        release_tx.send(()).expect("release publisher");
        let event = worker
            .join()
            .expect("worker should finish")
            .expect("delivery should complete before shutdown");
        assert_eq!(event.status, SpeechStatusKind::Copied);
        assert_eq!(event.nonce, Some(nonce));
        shutdown_locked_rx
            .recv()
            .expect("shutdown should wait for native delivery before acquiring the gate");
        shutdown_thread.join().expect("shutdown should finish");
        assert_eq!(publisher_calls.load(Ordering::Acquire), 1);
        assert!(state.shutting_down.load(Ordering::Acquire));
    }

    #[test]
    fn authorized_publish_uses_authorization_timestamp_for_copied_completion() {
        let mut controller = SpeechController::default();
        let nonce = SpeechSessionNonce(1);
        controller
            .start(Duration::from_secs(1))
            .expect("start should succeed");
        controller
            .stop(nonce, Duration::from_secs(2))
            .expect("stop should succeed");
        let authorized_at =
            Duration::from_secs(2) + MAX_SPEECH_OPERATION_DURATION - Duration::from_nanos(1);

        let event = complete_authorized_publish(&mut controller, nonce, authorized_at)
            .expect("authorized publish should complete as copied");

        assert_eq!(event.status, SpeechStatusKind::Copied);
        assert_eq!(event.error, None);
    }

    #[test]
    fn successful_publish_remains_copied_after_clock_crosses_deadline() {
        let mut controller = SpeechController::default();
        let nonce = SpeechSessionNonce(1);
        controller
            .start(Duration::ZERO)
            .expect("start should succeed");
        controller
            .stop(nonce, Duration::from_secs(30))
            .expect("stop should succeed");
        let finalization_started_at = Duration::from_secs(30);
        let finalization_deadline = finalization_started_at + MAX_SPEECH_OPERATION_DURATION;
        let mut times = [
            finalization_deadline - Duration::from_nanos(1),
            finalization_deadline,
        ]
        .into_iter();

        let event = publish_if_current(
            &mut controller,
            nonce,
            || times.next().expect("clock call should be bounded"),
            || Ok(()),
        )
        .expect("committed publication should complete");

        assert_eq!(event.status, SpeechStatusKind::Copied);
        assert_eq!(event.error, None);
        assert_eq!(times.next(), Some(finalization_deadline));
    }

    #[test]
    fn delayed_publisher_cannot_mutate_clipboard_at_session_deadline() {
        let mut controller = SpeechController::default();
        let nonce = SpeechSessionNonce(1);
        controller
            .start(Duration::ZERO)
            .expect("start should succeed");
        controller
            .stop(nonce, Duration::from_secs(30))
            .expect("stop should succeed");
        let published = AtomicBool::new(false);
        let finalization_deadline = Duration::from_secs(30) + MAX_SPEECH_OPERATION_DURATION;

        let result = publish_if_current(
            &mut controller,
            nonce,
            || finalization_deadline,
            || {
                published.store(true, Ordering::Release);
                Ok(())
            },
        );

        assert_eq!(
            result.expect("expiry should terminate session").status,
            SpeechStatusKind::Error
        );
        assert!(!published.load(Ordering::Acquire));
    }

    #[test]
    fn history_delay_crossing_deadline_blocks_publisher_and_leaves_history_unchanged() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::from_secs(30))
                .expect("stop should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);
        let published = AtomicBool::new(false);
        let finalization_deadline = Duration::from_secs(30) + MAX_SPEECH_OPERATION_DURATION;

        let result = publish_recorded_if_current(
            &state,
            nonce,
            "synthetic",
            || finalization_deadline,
            || {
                published.store(true, Ordering::Release);
                Ok(())
            },
        );

        assert_eq!(
            result.expect("timeout should terminate session").status,
            SpeechStatusKind::Error
        );
        assert!(!published.load(Ordering::Acquire));
        assert!(state.history.lock().expect("history").is_empty());
    }

    #[test]
    fn shutdown_during_history_work_blocks_publisher() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::from_secs(30))
                .expect("stop should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);
        let publisher_calls = AtomicU64::new(0);
        let finalization_deadline = Duration::from_secs(30) + MAX_SPEECH_OPERATION_DURATION;

        let result = publish_recorded_if_current(
            &state,
            nonce,
            "synthetic",
            || {
                state.invalidate();
                state.shutting_down.store(true, Ordering::Release);
                finalization_deadline - Duration::from_nanos(1)
            },
            || {
                publisher_calls.fetch_add(1, Ordering::AcqRel);
                Ok(())
            },
        );

        assert_eq!(result, Err(SpeechFailure::StateRace));
        assert_eq!(publisher_calls.load(Ordering::Acquire), 0);
        assert!(state.history.lock().expect("history").is_empty());
        assert_eq!(
            state
                .inner
                .lock()
                .expect("runtime should lock")
                .controller
                .status()
                .status,
            SpeechStatusKind::Transcribing
        );
    }

    #[test]
    fn recorded_publish_just_before_deadline_publishes_and_copies() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::from_secs(30))
                .expect("stop should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);
        let published = AtomicBool::new(false);
        let finalization_deadline = Duration::from_secs(30) + MAX_SPEECH_OPERATION_DURATION;

        let event = publish_recorded_if_current(
            &state,
            nonce,
            "synthetic",
            || finalization_deadline - Duration::from_nanos(1),
            || {
                published.store(true, Ordering::Release);
                Ok(())
            },
        )
        .expect("publication should complete");

        assert_eq!(event.status, SpeechStatusKind::Copied);
        assert!(published.load(Ordering::Acquire));
        assert_eq!(state.history.lock().expect("history")[0].outcome, "copied");
    }

    #[test]
    fn post_stop_failure_recovers_session_for_next_start() {
        let mut controller = SpeechController::default();
        let nonce = SpeechSessionNonce(1);
        controller
            .start(Duration::ZERO)
            .expect("start should succeed");
        controller
            .stop(nonce, Duration::ZERO)
            .expect("stop should succeed");

        recover_post_stop_failure(&mut controller, nonce, Duration::ZERO)
            .expect("active session should recover");
        assert!(controller.start(Duration::ZERO).is_ok());
    }

    #[test]
    fn timeout_invalidates_generation_before_new_start_can_lock_runtime() {
        let state = Arc::new(SpeechRuntimeState::default());
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::ZERO)
                .expect("stop should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);

        let event =
            expire_transcription_and_invalidate(&state, nonce, MAX_SPEECH_OPERATION_DURATION)
                .expect("timeout should expire active transcription");
        let mut inner = state.inner.lock().expect("new start should lock runtime");
        let next = inner
            .controller
            .start(MAX_SPEECH_OPERATION_DURATION)
            .expect("terminal state should permit new start");

        assert_eq!(event.status, SpeechStatusKind::Error);
        assert_eq!(state.generation.load(Ordering::Acquire), 2);
        assert_eq!(next.nonce, Some(SpeechSessionNonce(2)));
    }

    #[test]
    fn matching_copied_and_error_terminal_resets_emit_nonce_tagged_idle() {
        for terminal_status in [SpeechStatusKind::Copied, SpeechStatusKind::Error] {
            let state = SpeechRuntimeState::default();
            let nonce = SpeechSessionNonce(1);
            {
                let mut inner = state.inner.lock().expect("runtime should lock");
                inner
                    .controller
                    .start(Duration::ZERO)
                    .expect("start should succeed");
                inner
                    .controller
                    .stop(nonce, Duration::ZERO)
                    .expect("stop should succeed");
                match terminal_status {
                    SpeechStatusKind::Copied => {
                        inner.controller.complete_copied(nonce, Duration::ZERO)
                    }
                    SpeechStatusKind::Error => {
                        inner.controller.complete_error(nonce, Duration::ZERO)
                    }
                    _ => unreachable!(),
                }
                .expect("terminal completion should succeed");
            }
            state.generation.store(nonce.0, Ordering::Release);

            let idle = reset_terminal_if_current(&state, nonce, nonce.0)
                .expect("matching terminal should reset");

            assert_eq!(idle.status, SpeechStatusKind::Idle);
            assert_eq!(idle.nonce, Some(nonce));
        }
    }

    #[test]
    fn stale_terminal_reset_after_new_start_does_not_change_current_phase() {
        let state = SpeechRuntimeState::default();
        let stale_nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(stale_nonce, Duration::ZERO)
                .expect("stop should succeed");
            inner
                .controller
                .complete_copied(stale_nonce, Duration::ZERO)
                .expect("complete should succeed");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("new start should succeed");
        }
        state.generation.store(2, Ordering::Release);

        assert_eq!(reset_terminal_if_current(&state, stale_nonce, 1), None);
        let status = state
            .inner
            .lock()
            .expect("runtime should lock")
            .controller
            .status();
        assert_eq!(status.status, SpeechStatusKind::Recording);
        assert_eq!(status.nonce, Some(SpeechSessionNonce(2)));
    }

    #[test]
    fn stale_recording_limit_does_not_expire_or_reset_new_recording() {
        let state = SpeechRuntimeState::default();
        let stale_nonce = SpeechSessionNonce(1);
        let current_nonce = SpeechSessionNonce(2);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("first start should succeed");
            inner
                .controller
                .stop(stale_nonce, Duration::ZERO)
                .expect("first stop should succeed");
            inner
                .controller
                .complete_error(stale_nonce, Duration::ZERO)
                .expect("first completion should succeed");
            inner
                .controller
                .start(Duration::from_secs(1))
                .expect("new start should succeed");
        }
        state.generation.store(current_nonce.0, Ordering::Release);
        let current_timeout = Duration::from_secs(1) + MAX_RECORDING_DURATION;

        assert!(expire_recording_and_invalidate(&state, stale_nonce, current_timeout).is_none());
        assert_eq!(state.generation.load(Ordering::Acquire), current_nonce.0);
        assert_eq!(
            reset_terminal_if_current(&state, stale_nonce, stale_nonce.0),
            None
        );
        assert_eq!(
            state
                .inner
                .lock()
                .expect("runtime should lock")
                .controller
                .status(),
            crate::speech::SpeechStatusResponse {
                status: SpeechStatusKind::Recording,
                nonce: Some(current_nonce),
            }
        );

        let (error, capture) =
            expire_recording_and_invalidate(&state, current_nonce, current_timeout)
                .expect("current recording should expire");
        assert!(capture.is_none());
        assert_eq!(error.status, SpeechStatusKind::Error);
        assert_eq!(error.nonce, Some(current_nonce));
        let idle = reset_terminal_if_current(
            &state,
            current_nonce,
            state.generation.load(Ordering::Acquire),
        )
        .expect("matching timeout should reset");
        assert_eq!(idle.status, SpeechStatusKind::Idle);
        assert_eq!(idle.nonce, Some(current_nonce));
    }

    #[test]
    fn shutdown_suppresses_terminal_reset() {
        let state = SpeechRuntimeState::default();
        let nonce = SpeechSessionNonce(1);
        {
            let mut inner = state.inner.lock().expect("runtime should lock");
            inner
                .controller
                .start(Duration::ZERO)
                .expect("start should succeed");
            inner
                .controller
                .stop(nonce, Duration::ZERO)
                .expect("stop should succeed");
            inner
                .controller
                .complete_error(nonce, Duration::ZERO)
                .expect("complete should succeed");
        }
        state.generation.store(nonce.0, Ordering::Release);
        state.shutting_down.store(true, Ordering::Release);

        assert_eq!(reset_terminal_if_current(&state, nonce, nonce.0), None);
        assert_eq!(
            state
                .inner
                .lock()
                .expect("runtime should lock")
                .controller
                .status()
                .status,
            SpeechStatusKind::Error
        );
    }

    fn status(command: Option<VoiceFeedback>) -> SpeechStatusEvent {
        SpeechStatusEvent {
            status: SpeechStatusKind::Recording,
            nonce: Some(SpeechSessionNonce(3)),
            error: None,
            finalization_reason: None,
            command,
        }
    }

    #[test]
    fn busy_notice_reaches_the_indicator_only() {
        let indicator = crate::shell_windows::SPEECH_INDICATOR_LABEL;
        let top_bar = crate::shell_windows::TOP_BAR_LABEL;
        assert_eq!(
            project_status(status(None), true, indicator).command,
            Some(VoiceFeedback::Busy)
        );
        assert_eq!(project_status(status(None), true, top_bar).command, None);
        assert_eq!(project_status(status(None), false, indicator).command, None);
    }

    #[test]
    fn busy_notice_never_replaces_command_feedback() {
        let done = status(Some(VoiceFeedback::NoMatch));
        let shown = project_status(
            done.clone(),
            true,
            crate::shell_windows::SPEECH_INDICATOR_LABEL,
        );
        assert_eq!(shown, done);
    }
}

#[cfg(test)]
#[path = "speech_runtime_paste_publish_sec_tests.rs"]
mod paste_publish_sec_tests;
