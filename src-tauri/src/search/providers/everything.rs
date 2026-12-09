use crate::search::contracts::{
    SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState, SearchProviderId,
    SearchProviderReasonCode, SearchProviderTiming, SearchResult, SearchResultAction,
    SearchResultKind,
};
use crate::search::icons::icon_url_for_path;
#[cfg(test)]
use crate::search::test_observer::boundary_for;
use crate::search_sources::everything_ffi::{
    self, EverythingSdkError, EverythingSdkRawResult, EverythingSdkRequest, EverythingSdkResultKind,
};
use crate::search_sources::everything_install;
use crate::settings::EverythingSortMode;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const EVERYTHING_HEALTH_TTL: Duration = Duration::from_secs(30);
const EVERYTHING_MAX_QUERY_RESULTS: usize = 200;
const EVERYTHING_OVERFETCH: usize = 25;
const FOLDER_NAVIGATION_TERMS: &[&str] = &[
    "dev",
    "desktop",
    "downloads",
    "documents",
    "docs",
    "home",
    "profile",
    "repo",
    "repos",
    "projects",
];

#[derive(Clone, Debug)]
struct CachedEverythingState {
    refreshed_at: Instant,
    dll_path: Option<PathBuf>,
    health: SearchProviderHealth,
}

impl CachedEverythingState {
    fn is_fresh(&self, now: Instant) -> bool {
        now.duration_since(self.refreshed_at) <= EVERYTHING_HEALTH_TTL
    }
}

#[derive(Clone, Debug)]
pub(crate) struct EverythingDetection {
    pub(crate) dll_path: Option<PathBuf>,
    pub(crate) installed_exe_path: Option<PathBuf>,
    pub(crate) process_running: bool,
    pub(crate) service_running: bool,
}

pub(crate) const EVERYTHING_QUERY_DEADLINE: Duration = Duration::from_millis(350);
/// Upper bound on SDK calls running at once (superseded or abandoned workers included).
pub(crate) const EVERYTHING_MAX_LIVE_WORKERS: usize = 4;
/// A detection slower than this is logged (slow service manager / process snapshot).
const SLOW_DETECT_WARN: Duration = Duration::from_secs(5);

pub(crate) type EverythingQueryFn = std::sync::Arc<
    dyn Fn(&Path, &EverythingSdkRequest) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError>
        + Send
        + Sync,
>;
pub(crate) type EverythingDetectFn = std::sync::Arc<dyn Fn() -> EverythingDetection + Send + Sync>;

type QueryReply = Result<Vec<EverythingSdkRawResult>, EverythingSdkError>;

/// Job lifecycle, shared by the worker and the waiting caller.
const JOB_RUNNING: u8 = 0;
const JOB_FINISHED: u8 = 1;
/// The caller gave up (deadline) while the SDK call was still running.
const JOB_ABANDONED: u8 = 2;

/// Minimum gap between IPC-error triggered detections.
const IPC_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(2);
/// How often a waiting search re-checks whether a newer search superseded it.
const SUPERSEDE_POLL: Duration = Duration::from_millis(15);
/// Production health re-detection period (shorter than the 30 s TTL so searches never see stale health).
const EVERYTHING_HEALTH_REFRESH_INTERVAL: Duration = Duration::from_secs(25);

struct QueryJob {
    dll_path: PathBuf,
    request: EverythingSdkRequest,
    reply: Sender<QueryReply>,
    state: Arc<AtomicU8>,
}

/// Handle to one query worker thread. Dropping it closes the job channel, so the thread exits as soon as its
/// current (possibly hung) call returns.
struct QueryWorker {
    jobs: Sender<QueryJob>,
    /// True while a job is queued or running on this worker.
    busy: Arc<AtomicBool>,
}

/// Dispatched job as seen by the caller.
struct DispatchedJob {
    state: Arc<AtomicU8>,
}

#[derive(Default)]
struct RuntimeState {
    cached: Option<CachedEverythingState>,
    worker: Option<QueryWorker>,
    refresh_in_flight: bool,
    /// Sequence of the search that wrote `cached.health` last; older searches never overwrite newer ones.
    health_sequence: u64,
    last_ipc_refresh: Option<Instant>,
    /// SDK calls dispatched and not yet finished (running, superseded or abandoned), with their start time.
    inflight: Vec<InFlightJob>,
}

struct InFlightJob {
    state: Arc<AtomicU8>,
    started: Instant,
}

impl RuntimeState {
    /// Drops finished jobs; what remains are SDK calls that are still running.
    fn prune_inflight(&mut self) {
        self.inflight
            .retain(|job| job.state.load(Ordering::SeqCst) != JOB_FINISHED);
    }
}

struct RuntimeInner {
    detect: EverythingDetectFn,
    query: EverythingQueryFn,
    state: Mutex<RuntimeState>,
    /// Number of abandoned (timed-out) SDK calls still running. While > 0 the SDK is busy: searches
    /// short-circuit and detection does not reset the Timeout health.
    hung_calls: Arc<AtomicUsize>,
}

/// Clears `refresh_in_flight` even if detection panics.
struct RefreshGuard<'a>(&'a RuntimeInner);

impl Drop for RefreshGuard<'_> {
    fn drop(&mut self) {
        self.0.lock_state().refresh_in_flight = false;
    }
}

/// Runs on the worker for every job, also when the query fn panics: marks the job finished, releases the
/// worker and, if the caller had abandoned the job, releases the SDK-busy count.
struct JobCompletion {
    state: Arc<AtomicU8>,
    busy: Arc<AtomicBool>,
    hung_calls: Arc<AtomicUsize>,
}

impl Drop for JobCompletion {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::SeqCst);
        if self.state.swap(JOB_FINISHED, Ordering::SeqCst) == JOB_ABANDONED {
            self.hung_calls.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl RuntimeInner {
    fn lock_state(&self) -> MutexGuard<'_, RuntimeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs detection unless one is already in flight (shared gate for timer, on-demand and blocking callers).
    fn refresh_blocking(&self) {
        {
            let mut state = self.lock_state();
            if state.refresh_in_flight {
                return;
            }
            state.refresh_in_flight = true;
        }
        let _guard = RefreshGuard(self);
        // Detection runs with NO lock held: it may be slow (process snapshot, service manager).
        let detect_started = Instant::now();
        let detected = (self.detect)();
        if detect_started.elapsed() > SLOW_DETECT_WARN {
            tracing::warn!(
                elapsed_ms = detect_started.elapsed().as_millis() as u64,
                "Everything health detection was slow"
            );
        }
        let detected_health = health_from_detection(&detected);
        let mut state = self.lock_state();
        // An abandoned SDK call still in flight keeps its Timeout/busy health; detection cannot know better.
        let keep_health = self.hung_calls.load(Ordering::SeqCst) > 0;
        let health = match state.cached.as_ref() {
            Some(cached) if keep_health => cached.health.clone(),
            _ => detected_health,
        };
        state.cached = Some(CachedEverythingState {
            refreshed_at: Instant::now(),
            dll_path: detected.dll_path.clone(),
            health,
        });
    }

    /// Writes search-outcome health unless a newer search already did.
    fn store_health(&self, sequence: u64, health: &SearchProviderHealth) {
        let mut state = self.lock_state();
        if sequence < state.health_sequence {
            return;
        }
        state.health_sequence = sequence;
        if let Some(cached) = state.cached.as_mut() {
            cached.health = health.clone();
        }
    }

    /// Fire-and-forget detection on a background thread; coalesced with the shared in-flight gate.
    fn request_background_refresh(self: &Arc<Self>) {
        if self.lock_state().refresh_in_flight {
            return;
        }
        let inner = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("jasonshell-everything-health".to_string())
            .spawn(move || inner.refresh_blocking());
    }

    /// IPC errors ask for a re-detect, at most once per `IPC_REFRESH_MIN_INTERVAL`.
    fn request_ipc_refresh(self: &Arc<Self>) {
        {
            let mut state = self.lock_state();
            let now = Instant::now();
            if state
                .last_ipc_refresh
                .is_some_and(|last| now.duration_since(last) < IPC_REFRESH_MIN_INTERVAL)
            {
                return;
            }
            state.last_ipc_refresh = Some(now);
        }
        self.request_background_refresh();
    }

    /// Sends a job to an idle worker. A worker that is still busy (superseded or abandoned call) is replaced
    /// so the newest query never queues behind it.
    fn dispatch(
        &self,
        dll_path: PathBuf,
        request: EverythingSdkRequest,
        reply: Sender<QueryReply>,
    ) -> Result<DispatchedJob, EverythingSdkError> {
        let state_flag = Arc::new(AtomicU8::new(JOB_RUNNING));
        let mut job = QueryJob {
            dll_path,
            request,
            reply,
            state: Arc::clone(&state_flag),
        };
        for _ in 0..2 {
            let mut state = self.lock_state();
            state.prune_inflight();
            if state.inflight.len() >= EVERYTHING_MAX_LIVE_WORKERS {
                return Err(EverythingSdkError::QueryFailed(format!(
                    "Everything {}: {} earlier queries are still running",
                    everything_ffi::SDK_BUSY_MARKER,
                    state.inflight.len()
                )));
            }
            let reusable = state
                .worker
                .as_ref()
                .is_some_and(|worker| !worker.busy.load(Ordering::SeqCst));
            if !reusable {
                state.worker = Some(spawn_query_worker(
                    Arc::clone(&self.query),
                    Arc::clone(&self.hung_calls),
                )?);
            }
            let worker = state.worker.as_ref().expect("worker just ensured");
            worker.busy.store(true, Ordering::SeqCst);
            match worker.jobs.send(job) {
                Ok(()) => {
                    state.inflight.push(InFlightJob {
                        state: Arc::clone(&state_flag),
                        started: Instant::now(),
                    });
                    return Ok(DispatchedJob { state: state_flag });
                }
                Err(returned) => {
                    // Worker thread died (panic in the query fn); replace it and retry once.
                    job = returned.0;
                    state.worker = None;
                }
            }
        }
        Err(EverythingSdkError::QueryFailed(
            "Everything query worker unavailable".to_string(),
        ))
    }

    /// True while the SDK cannot take a new call: an abandoned call is still inside it, or any earlier call
    /// (even a merely superseded one) has been running longer than `deadline`.
    fn sdk_blocked(&self, deadline: Duration) -> bool {
        if self.hung_calls.load(Ordering::SeqCst) > 0 {
            return true;
        }
        let mut state = self.lock_state();
        state.prune_inflight();
        state
            .inflight
            .iter()
            .any(|job| job.started.elapsed() > deadline)
    }

    /// The caller's deadline passed. Returns true when the SDK call is genuinely still running (now counted as
    /// hung); false when it finished in the meantime and its reply is waiting.
    fn abandon(&self, job: &DispatchedJob) -> bool {
        // Count first so the worker's completion (which decrements) can never underflow.
        self.hung_calls.fetch_add(1, Ordering::SeqCst);
        if job
            .state
            .compare_exchange(
                JOB_RUNNING,
                JOB_ABANDONED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
        {
            true
        } else {
            self.hung_calls.fetch_sub(1, Ordering::SeqCst);
            false
        }
    }
}

fn spawn_query_worker(
    query: EverythingQueryFn,
    hung_calls: Arc<AtomicUsize>,
) -> Result<QueryWorker, EverythingSdkError> {
    let (jobs, inbox) = channel::<QueryJob>();
    let busy = Arc::new(AtomicBool::new(false));
    let worker_busy = Arc::clone(&busy);
    std::thread::Builder::new()
        .name("jasonshell-everything-query".to_string())
        .spawn(move || {
            while let Ok(job) = inbox.recv() {
                let completion = JobCompletion {
                    state: Arc::clone(&job.state),
                    busy: Arc::clone(&worker_busy),
                    hung_calls: Arc::clone(&hung_calls),
                };
                let reply = query(&job.dll_path, &job.request);
                // Release the worker and the SDK-busy count before replying.
                drop(completion);
                // The caller may have timed out or been superseded and dropped its receiver: a late reply is
                // discarded here and never touches health or later results.
                let _ = job.reply.send(reply);
            }
        })
        .map_err(|error| {
            EverythingSdkError::QueryFailed(format!(
                "Everything query worker failed to start: {error}"
            ))
        })?;
    Ok(QueryWorker { jobs, busy })
}

enum WaitOutcome {
    Reply(QueryReply),
    TimedOut,
    Superseded,
    WorkerStopped,
}

fn busy_timeout_health() -> SearchProviderHealth {
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Degraded,
        reason_code: Some(SearchProviderReasonCode::Timeout),
        message: Some("Everything is still busy with an earlier query that timed out".to_string()),
    }
}

fn not_initialized_health() -> SearchProviderHealth {
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Degraded,
        reason_code: Some(SearchProviderReasonCode::NotInitialized),
        message: Some("Everything health not yet detected".to_string()),
    }
}

fn ready_after_query_health() -> SearchProviderHealth {
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Ready,
        reason_code: None,
        message: Some("Everything query succeeded".to_string()),
    }
}

fn timeout_health(deadline: Duration) -> SearchProviderHealth {
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Degraded,
        reason_code: Some(SearchProviderReasonCode::Timeout),
        message: Some(format!(
            "Everything query timed out after {} ms",
            deadline.as_millis()
        )),
    }
}

/// Everything provider runtime: cached health (refreshed off the query path) plus a replaceable query worker
/// thread so a hung SDK call can never block or wedge the latest search.
///
/// Residual risk: the SDK is a process-global, non-reentrant C API guarded by `EVERYTHING_SDK_LOCK` inside the
/// real query fn. While an abandoned worker is still stuck inside the SDK it holds that lock, so replacement
/// workers fail fast with a bounded "SDK busy" provider error (Degraded) instead of hanging; Everything rows
/// return once the stuck call completes.
pub(crate) struct EverythingRuntime {
    inner: Arc<RuntimeInner>,
}

impl EverythingRuntime {
    pub(crate) fn new(detect: EverythingDetectFn, query: EverythingQueryFn) -> Self {
        Self {
            inner: Arc::new(RuntimeInner {
                detect,
                query,
                state: Mutex::new(RuntimeState::default()),
                hung_calls: Arc::new(AtomicUsize::new(0)),
            }),
        }
    }

    /// Number of SDK calls still running (current, superseded or abandoned workers).
    #[cfg(test)]
    pub(crate) fn live_workers(&self) -> usize {
        let mut state = self.inner.lock_state();
        state.prune_inflight();
        state.inflight.len()
    }

    /// Non-blocking: schedules a detection on a background thread unless one is already running.
    #[cfg(test)]
    pub(crate) fn request_background_refresh(&self) {
        self.inner.request_background_refresh();
    }

    /// Runs detection on the calling thread. Never call from the query path.
    #[cfg(test)]
    pub(crate) fn refresh_health_blocking(&self) {
        self.inner.refresh_blocking();
    }

    #[cfg(test)]
    pub(crate) fn health_snapshot(&self) -> SearchProviderHealth {
        self.inner
            .lock_state()
            .cached
            .as_ref()
            .map(|cached| cached.health.clone())
            .unwrap_or_else(not_initialized_health)
    }

    /// Starts a background loop that re-detects health every `interval`. It survives detection panics and
    /// exits once the runtime is dropped (it only holds a `Weak` reference between ticks).
    pub(crate) fn spawn_health_refresher(&self, interval: Duration) {
        let weak = Arc::downgrade(&self.inner);
        let _ = std::thread::Builder::new()
            .name("jasonshell-everything-health-timer".to_string())
            .spawn(move || loop {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    inner.refresh_blocking();
                }));
                drop(inner);
                std::thread::sleep(interval);
            });
    }

    /// Waits for the worker reply until `deadline`, yielding early when a newer search supersedes this one.
    fn wait_for_reply(
        &self,
        job: &DispatchedJob,
        reply_rx: &Receiver<QueryReply>,
        deadline: Duration,
        sequence: u64,
        is_latest: &(dyn Fn(u64) -> bool + Send + Sync),
    ) -> WaitOutcome {
        let end = Instant::now() + deadline;
        loop {
            let now = Instant::now();
            if now >= end {
                // Deadline: either the call is still running (abandon it) or its reply just landed.
                return if self.inner.abandon(job) {
                    WaitOutcome::TimedOut
                } else {
                    match reply_rx.recv() {
                        Ok(reply) => WaitOutcome::Reply(reply),
                        Err(_) => WaitOutcome::WorkerStopped,
                    }
                };
            }
            match reply_rx.recv_timeout((end - now).min(SUPERSEDE_POLL)) {
                Ok(reply) => return WaitOutcome::Reply(reply),
                Err(RecvTimeoutError::Disconnected) => return WaitOutcome::WorkerStopped,
                Err(RecvTimeoutError::Timeout) => {
                    if !is_latest(sequence) {
                        // The busy worker is replaced by the next dispatch; its late reply is dropped.
                        return WaitOutcome::Superseded;
                    }
                }
            }
        }
    }

    pub(crate) fn search(
        &self,
        query: &str,
        limit: usize,
        sequence: u64,
        deadline: Duration,
        is_latest: &(dyn Fn(u64) -> bool + Send + Sync),
    ) -> EverythingSearchRun {
        let started_at = crate::search::contracts::iso_now();
        let started = Instant::now();
        let normalized_query = query.trim();

        let (cached, dll_path) = {
            let state = self.inner.lock_state();
            (
                state.cached.clone(),
                state
                    .cached
                    .as_ref()
                    .and_then(|cached| cached.dll_path.clone()),
            )
        };
        // Health is refreshed only in the background: unprimed or past its TTL schedules a refresh and carries on.
        if cached
            .as_ref()
            .is_none_or(|cached| !cached.is_fresh(started))
        {
            self.inner.request_background_refresh();
        }
        let cache_state = if cached.is_some() {
            SearchProviderCacheState::Hit
        } else {
            SearchProviderCacheState::Miss
        };
        let mut health = cached
            .map(|cached| cached.health)
            .unwrap_or_else(not_initialized_health);

        let mut results = Vec::new();
        let mut sdk_latency_ms = None;
        let mut discarded_as_stale = false;
        let mut query_succeeded = false;

        if !normalized_query.is_empty() {
            if let Some(dll_path) = dll_path {
                if !is_latest(sequence) {
                    discarded_as_stale = true;
                } else {
                    let mode = classify_everything_query(normalized_query);
                    let request = everything_request_for_mode(normalized_query, limit, mode);
                    let max_results = request.max_results;
                    if self.inner.sdk_blocked(deadline) {
                        // An earlier call is still inside the (process-global) SDK: fail fast, no query().
                        health = busy_timeout_health();
                    } else {
                        #[cfg(test)]
                        boundary_for(SearchProviderId::Everything);
                        let (reply, reply_rx) = channel::<QueryReply>();
                        let sdk_started = Instant::now();
                        match self.inner.dispatch(dll_path, request, reply) {
                            Err(error) => {
                                health = health_for_error(&error);
                                self.inner.store_health(sequence, &health);
                            }
                            Ok(job) => {
                                let outcome = self
                                    .wait_for_reply(&job, &reply_rx, deadline, sequence, is_latest);
                                sdk_latency_ms = Some(sdk_started.elapsed().as_secs_f64() * 1000.0);
                                match outcome {
                                    WaitOutcome::Superseded => {
                                        // A newer search owns health; this one just yields.
                                        discarded_as_stale = true;
                                    }
                                    WaitOutcome::Reply(Ok(raw_results)) => {
                                        if is_latest(sequence) {
                                            results = raw_results
                                                .iter()
                                                .take(max_results)
                                                .map(|result| {
                                                    map_sdk_result_for_mode(
                                                        result,
                                                        mode,
                                                        normalized_query,
                                                    )
                                                })
                                                .collect();
                                            query_succeeded = true;
                                        } else {
                                            discarded_as_stale = true;
                                        }
                                        health = ready_after_query_health();
                                        self.inner.store_health(sequence, &health);
                                    }
                                    WaitOutcome::Reply(Err(error)) => {
                                        let ipc_down =
                                            matches!(error, EverythingSdkError::IpcUnavailable);
                                        health = health_for_error(&error);
                                        self.inner.store_health(sequence, &health);
                                        if ipc_down {
                                            self.inner.request_ipc_refresh();
                                        }
                                    }
                                    WaitOutcome::TimedOut => {
                                        health = timeout_health(deadline);
                                        self.inner.store_health(sequence, &health);
                                    }
                                    WaitOutcome::WorkerStopped => {
                                        health =
                                            health_for_error(&EverythingSdkError::QueryFailed(
                                                "Everything query worker stopped unexpectedly"
                                                    .to_string(),
                                            ));
                                        self.inner.store_health(sequence, &health);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let result_count = results.len();
        EverythingSearchRun {
            results,
            timing: SearchProviderTiming {
                provider_id: SearchProviderId::Everything,
                started_at,
                ended_at: Some(crate::search::contracts::iso_now()),
                duration_ms: started.elapsed().as_secs_f64() * 1000.0,
                cache: cache_state,
                cache_age_ms: None,
                result_count,
                applied: true,
                discarded_as_stale,
            },
            health,
            sdk_latency_ms,
            query_succeeded,
        }
    }
}

static EVERYTHING_RUNTIME: OnceLock<EverythingRuntime> = OnceLock::new();

/// Production runtime: one per process, health re-detected on a background timer (and after IPC errors).
pub(crate) fn global_everything_runtime() -> &'static EverythingRuntime {
    EVERYTHING_RUNTIME.get_or_init(|| {
        let runtime =
            EverythingRuntime::new(Arc::new(detect_everything), Arc::new(run_everything_query));
        runtime.spawn_health_refresher(EVERYTHING_HEALTH_REFRESH_INTERVAL);
        runtime
    })
}

/// Starts the global runtime (and its first health detection) before the first keystroke.
pub(crate) fn prewarm_everything_runtime() {
    let _ = global_everything_runtime();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EverythingQueryMode {
    SimpleName,
    PathLike,
    FolderNavigation,
    AppLike,
}

#[derive(Clone, Debug)]
pub(crate) struct EverythingSearchRun {
    pub(crate) results: Vec<SearchResult>,
    pub(crate) timing: SearchProviderTiming,
    pub(crate) health: SearchProviderHealth,
    sdk_latency_ms: Option<f64>,
    pub(crate) query_succeeded: bool,
}

#[cfg(test)]
pub(crate) fn test_everything_run(
    results: Vec<SearchResult>,
    timing: SearchProviderTiming,
    health: SearchProviderHealth,
    sdk_latency_ms: Option<f64>,
) -> EverythingSearchRun {
    test_everything_run_with_outcome(results, timing, health, sdk_latency_ms, false)
}

#[cfg(test)]
pub(crate) fn test_everything_run_with_outcome(
    results: Vec<SearchResult>,
    timing: SearchProviderTiming,
    health: SearchProviderHealth,
    sdk_latency_ms: Option<f64>,
    query_succeeded: bool,
) -> EverythingSearchRun {
    EverythingSearchRun {
        results,
        timing,
        health,
        sdk_latency_ms,
        query_succeeded,
    }
}

pub(crate) fn search_everything(query: &str, limit: usize) -> EverythingSearchRun {
    global_everything_runtime().search(query, limit, u64::MAX, EVERYTHING_QUERY_DEADLINE, &|_| true)
}

pub(crate) fn search_everything_latest_only(
    query: &str,
    limit: usize,
    sequence: u64,
    is_latest: fn(u64) -> bool,
) -> EverythingSearchRun {
    global_everything_runtime().search(
        query,
        limit,
        sequence,
        EVERYTHING_QUERY_DEADLINE,
        &is_latest,
    )
}

fn detect_everything() -> EverythingDetection {
    let install = everything_install::detect_everything_installation();
    let sdk = everything_ffi::detect_system_sdk(install.installed_exe_path.as_deref());
    EverythingDetection {
        dll_path: sdk.dll_path,
        installed_exe_path: install.installed_exe_path,
        process_running: install.process_running,
        service_running: install.service_running,
    }
}

fn health_from_detection(detection: &EverythingDetection) -> SearchProviderHealth {
    if detection.dll_path.is_none() {
        return SearchProviderHealth {
            provider_id: SearchProviderId::Everything,
            state: SearchProviderHealthState::Degraded,
            reason_code: Some(SearchProviderReasonCode::SdkMissing),
            message: Some(everything_ffi::sdk_missing_message().to_string()),
        };
    }
    if !detection.process_running {
        return SearchProviderHealth {
            provider_id: SearchProviderId::Everything,
            state: if detection.installed_exe_path.is_some() {
                SearchProviderHealthState::Degraded
            } else {
                SearchProviderHealthState::Unavailable
            },
            reason_code: Some(SearchProviderReasonCode::IpcUnavailable),
            message: Some("Everything process is not running".to_string()),
        };
    }
    // A running Everything process without the Windows service is a normal portable/per-user setup: Ready.
    // `service_running` is informational only; a failed query degrades health truthfully instead.
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Ready,
        reason_code: None,
        message: Some("Everything SDK path and runtime health are cached".to_string()),
    }
}

fn run_everything_query(
    dll_path: &Path,
    request: &EverythingSdkRequest,
) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> {
    everything_ffi::query_everything_sdk(dll_path, request)
}

fn health_for_error(error: &EverythingSdkError) -> SearchProviderHealth {
    let reason_code = match error {
        // The SDK lock wait ("SDK busy") means an earlier call is still inside the SDK: same as a timeout.
        EverythingSdkError::QueryFailed(message)
            if message.contains(everything_ffi::SDK_BUSY_MARKER) =>
        {
            SearchProviderReasonCode::Timeout
        }
        EverythingSdkError::IpcUnavailable => SearchProviderReasonCode::IpcUnavailable,
        EverythingSdkError::QueryFailed(_) => SearchProviderReasonCode::ProviderError,
    };
    SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state: SearchProviderHealthState::Degraded,
        reason_code: Some(reason_code),
        message: Some(format!("Everything query failed: {error:?}")),
    }
}

fn everything_request(query: &str, limit: usize) -> EverythingSdkRequest {
    everything_request_for_mode(query, limit, classify_everything_query(query))
}

fn everything_request_for_mode(
    query: &str,
    limit: usize,
    mode: EverythingQueryMode,
) -> EverythingSdkRequest {
    EverythingSdkRequest {
        query: query.to_string(),
        max_results: bounded_everything_limit(limit),
        full_path_search: mode == EverythingQueryMode::PathLike,
        sort: everything_sort_for_mode(mode),
        content_search_enabled: false,
    }
}

fn everything_sort_for_mode(mode: EverythingQueryMode) -> EverythingSortMode {
    match mode {
        EverythingQueryMode::PathLike => EverythingSortMode::PathAsc,
        EverythingQueryMode::AppLike => EverythingSortMode::RunCountDesc,
        EverythingQueryMode::SimpleName | EverythingQueryMode::FolderNavigation => {
            EverythingSortMode::NameAsc
        }
    }
}

fn classify_everything_query(query: &str) -> EverythingQueryMode {
    let trimmed = query.trim();
    let normalized = normalize(trimmed);
    let tokens = normalized
        .split_whitespace()
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>();

    if is_path_like_query(trimmed) {
        return EverythingQueryMode::PathLike;
    }
    if tokens
        .iter()
        .any(|token| FOLDER_NAVIGATION_TERMS.contains(token))
    {
        return EverythingQueryMode::FolderNavigation;
    }
    if is_app_like_query(trimmed, &tokens) {
        return EverythingQueryMode::AppLike;
    }
    EverythingQueryMode::SimpleName
}

fn is_path_like_query(query: &str) -> bool {
    let trimmed = query.trim();
    trimmed.contains('\\')
        || trimmed.contains('/')
        || trimmed.starts_with('~')
        || trimmed.starts_with('.')
        || trimmed.chars().nth(1).map(|ch| ch == ':').unwrap_or(false)
}

fn is_app_like_query(query: &str, tokens: &[&str]) -> bool {
    let lower = query.to_ascii_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".lnk") {
        return true;
    }
    if tokens
        .iter()
        .any(|token| matches!(*token, "app" | "apps" | "program" | "programs" | "launch"))
    {
        return true;
    }
    if tokens.is_empty() || tokens.len() > 3 {
        return false;
    }
    if tokens
        .iter()
        .any(|token| token.chars().any(|ch| ch.is_ascii_digit()))
    {
        return false;
    }

    tokens
        .iter()
        .all(|token| token.chars().all(|ch| ch.is_ascii_alphabetic()))
}

fn bounded_everything_limit(limit: usize) -> usize {
    limit
        .saturating_add(EVERYTHING_OVERFETCH)
        .clamp(1, EVERYTHING_MAX_QUERY_RESULTS)
}

fn map_sdk_result(result: &EverythingSdkRawResult) -> SearchResult {
    map_sdk_result_for_mode(result, EverythingQueryMode::SimpleName, "")
}

fn map_sdk_result_for_mode(
    result: &EverythingSdkRawResult,
    mode: EverythingQueryMode,
    query: &str,
) -> SearchResult {
    let kind = match result.kind {
        EverythingSdkResultKind::File if is_app_candidate(&result.full_path) => {
            SearchResultKind::App
        }
        EverythingSdkResultKind::File => SearchResultKind::File,
        EverythingSdkResultKind::Folder | EverythingSdkResultKind::Volume => {
            SearchResultKind::Folder
        }
    };
    let path = result.full_path.display().to_string();
    let kind_label = result_kind_label(kind);
    let title = display_name(&result.full_path, kind);
    let action = match kind {
        SearchResultKind::App => SearchResultAction::OpenApp { path: path.clone() },
        SearchResultKind::Folder => SearchResultAction::OpenFolder { path: path.clone() },
        _ => SearchResultAction::OpenFile { path: path.clone() },
    };
    let subtitle = result
        .full_path
        .parent()
        .map(|parent| format!("{kind_label} - {}", parent.display()))
        .unwrap_or_else(|| kind_label.to_string());
    let legacy_kind = legacy_kind(kind);
    SearchResult {
        id: format!("everything:{legacy_kind}:{}", normalize_record_key(&path)),
        provider_id: SearchProviderId::Everything,
        kind,
        title: title.clone(),
        subtitle: Some(subtitle),
        path: Some(path.clone()),
        action,
        // Title words only. The path, provider names, and highlight indexes are not searchable text.
        terms: token_terms(&title),
        aliases: Vec::new(),
        score: score_everything_result(result, kind, mode, query),
        provider_signal: everything_run_count_signal(result.run_count),
        match_reason: "everythingName".to_string(),
        record_key: format!("everything:{legacy_kind}:{}", normalize_record_key(&path)),
        title_highlight_data: result
            .highlighted_file_name
            .as_deref()
            .map(parse_everything_highlight_indexes)
            .unwrap_or_default(),
        subtitle_highlight_data: Vec::new(),
        icon_url: icon_url_for_path(&result.full_path),
        reserve: false,
    }
}

fn score_everything_result(
    result: &EverythingSdkRawResult,
    kind: SearchResultKind,
    mode: EverythingQueryMode,
    query: &str,
) -> i32 {
    let base = match kind {
        SearchResultKind::App => 1_300,
        SearchResultKind::Folder => 880,
        _ => 720,
    };
    base + result.run_count.min(20) as i32
        + folder_navigation_boost(result, kind, mode, query)
        + app_like_boost(kind, mode)
}

#[cfg(test)]
pub(crate) fn test_everything_result_from_run_count(
    path: &str,
    kind: EverythingSdkResultKind,
    run_count: u32,
    query: &str,
) -> SearchResult {
    let raw = EverythingSdkRawResult {
        full_path: PathBuf::from(path),
        kind,
        run_count,
        highlighted_file_name: None,
    };
    let mode = classify_everything_query(query);
    map_sdk_result_for_mode(&raw, mode, query)
}

#[cfg(test)]
pub(crate) fn test_everything_run_count_signal(run_count: u32) -> i32 {
    everything_run_count_signal(run_count)
}

fn everything_run_count_signal(run_count: u32) -> i32 {
    ((run_count.min(20) as i32) * 50) / 20
}

fn folder_navigation_boost(
    result: &EverythingSdkRawResult,
    kind: SearchResultKind,
    mode: EverythingQueryMode,
    query: &str,
) -> i32 {
    if mode != EverythingQueryMode::FolderNavigation || kind != SearchResultKind::Folder {
        return 0;
    }
    let normalized_query = normalize(query);
    let path = normalize(&result.full_path.display().to_string());
    let title = display_name(&result.full_path, kind);
    let normalized_title = normalize(&title);
    let important_root = normalized_query == "dev"
        && (path == "c dev" || normalized_title == "dev" || normalized_title == "c dev");
    if important_root {
        900
    } else {
        220
    }
}

fn app_like_boost(kind: SearchResultKind, mode: EverythingQueryMode) -> i32 {
    if mode == EverythingQueryMode::AppLike && kind == SearchResultKind::App {
        350
    } else {
        0
    }
}

fn display_name(path: &Path, kind: SearchResultKind) -> String {
    let name = if kind == SearchResultKind::Folder {
        path.file_name()
    } else {
        path.file_stem().or_else(|| path.file_name())
    };
    name.map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn result_kind_label(kind: SearchResultKind) -> &'static str {
    match kind {
        SearchResultKind::App => "Application",
        SearchResultKind::Folder => "Folder",
        _ => "File",
    }
}

fn legacy_kind(kind: SearchResultKind) -> &'static str {
    match kind {
        SearchResultKind::App => "app",
        SearchResultKind::Folder => "folder",
        _ => "file",
    }
}

fn is_app_candidate(path: &Path) -> bool {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if extension == "lnk" {
        return is_start_menu_or_desktop_shortcut(path);
    }
    if extension != "exe" {
        return false;
    }

    let path_text = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', r"\");
    if path_text.contains(r"\windows\") || path_text.contains(r"\windows.old\") {
        return false;
    }
    if path_text.contains(r"\uninstall")
        || path_text.contains(r"\installer")
        || path_text.contains(r"\setup")
        || path_text.contains(r"\update")
        || path_text.contains(r"\helper")
    {
        return false;
    }

    path_text.contains(r"\program files\")
        || path_text.contains(r"\program files (x86)\")
        || path_text.contains(r"\appdata\local\")
        || path_text.contains(r"\appdata\roaming\")
        || path_text.contains(r"\windowsapps\")
}

fn is_start_menu_or_desktop_shortcut(path: &Path) -> bool {
    let path_text = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', r"\");
    path_text.contains(r"\start menu\programs\") || path_text.contains(r"\desktop\")
}

fn parse_everything_highlight_indexes(value: &str) -> Vec<usize> {
    let mut highlighted = Vec::new();
    let mut in_highlight = false;
    let mut range_start: Option<usize> = None;
    let mut actual_index = 0usize;
    let chars = value.chars().collect::<Vec<_>>();
    let mut index = 0usize;

    while index < chars.len() {
        if chars[index] == '*' {
            if chars.get(index + 1) == Some(&'*') {
                if in_highlight {
                    range_start.get_or_insert(actual_index);
                }
                actual_index += 1;
                index += 2;
                continue;
            }
            if in_highlight {
                if let Some(start) = range_start.take() {
                    highlighted.extend([start, actual_index.saturating_sub(start)]);
                }
            }
            in_highlight = !in_highlight;
            if in_highlight {
                range_start = Some(actual_index);
            }
            index += 1;
            continue;
        }

        actual_index += 1;
        index += 1;
    }
    if in_highlight {
        if let Some(start) = range_start {
            highlighted.extend([start, actual_index.saturating_sub(start)]);
        }
    }

    highlighted
}

fn compress_highlight_indexes(indexes: Vec<usize>) -> Vec<usize> {
    if indexes.is_empty() {
        return Vec::new();
    }
    let mut indexes = indexes;
    indexes.sort_unstable();
    indexes.dedup();

    let mut compressed = Vec::new();
    let mut start = indexes[0];
    let mut previous = indexes[0];

    for index in indexes.into_iter().skip(1) {
        if index == previous + 1 {
            previous = index;
            continue;
        }
        compressed.extend([start, previous - start + 1]);
        start = index;
        previous = index;
    }
    compressed.extend([start, previous - start + 1]);
    compressed
}

fn token_terms(value: &str) -> Vec<String> {
    normalize(value)
        .split(' ')
        .filter(|token| !token.is_empty())
        .take(16)
        .map(str::to_string)
        .collect()
}

fn normalize_record_key(path: &str) -> String {
    path.trim().replace('/', r"\").to_lowercase()
}

fn normalize(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
        .replace(['_', '-', '.', '/', '\\', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::everything_reliability_tests::search_with_stub_sdk;
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn phase3_stale_sequence_does_not_enter_everything_sdk_boundary() {
        let sdk_entries = Arc::new(AtomicUsize::new(0));
        let entries = Arc::clone(&sdk_entries);
        let run = search_with_stub_sdk(
            "spotify",
            10,
            90,
            move |_, _| {
                entries.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            },
            |_| false,
        );

        assert_eq!(sdk_entries.load(Ordering::SeqCst), 0);
        assert!(run.timing.discarded_as_stale);
        assert!(run.results.is_empty());
    }

    #[test]
    fn phase3_sequence_is_checked_again_after_everything_lock_wait() {
        // Runtime analogue of the old "re-check after the lock wait": the sequence goes stale while the SDK
        // call is in flight, so its rows must be discarded instead of published.
        let sdk_entries = Arc::new(AtomicUsize::new(0));
        let latest = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(gate);

        let entries = Arc::clone(&sdk_entries);
        let latest_for_worker = Arc::clone(&latest);
        let worker = std::thread::spawn(move || {
            search_with_stub_sdk(
                "spotify",
                10,
                90,
                move |_, _| {
                    entries.fetch_add(1, Ordering::SeqCst);
                    let _ = gate.lock().unwrap().recv();
                    Ok(vec![EverythingSdkRawResult {
                        full_path: PathBuf::from(r"C:\x\spotify.exe"),
                        kind: EverythingSdkResultKind::File,
                        run_count: 0,
                        highlighted_file_name: None,
                    }])
                },
                move |_| latest_for_worker.load(Ordering::SeqCst),
            )
        });

        while sdk_entries.load(Ordering::SeqCst) < 1 {
            std::thread::yield_now();
        }
        latest.store(false, Ordering::SeqCst);
        let _ = release.send(());
        let run = worker.join().expect("Everything worker completes");

        assert_eq!(sdk_entries.load(Ordering::SeqCst), 1);
        assert!(run.timing.discarded_as_stale);
        assert!(run.results.is_empty());
        assert!(!run.query_succeeded);
    }

    #[test]
    fn phase2_everything_run_count_signal_matches_approved_cap_scale() {
        assert_eq!(test_everything_run_count_signal(0), 0);
        assert_eq!(test_everything_run_count_signal(10), 25);
        assert_eq!(test_everything_run_count_signal(20), 50);
        assert_eq!(test_everything_run_count_signal(100), 50);
    }

    #[test]
    fn cached_health_has_explicit_ttl() {
        let state = CachedEverythingState {
            refreshed_at: Instant::now(),
            dll_path: Some(PathBuf::from(r"C:\Everything64.dll")),
            health: SearchProviderHealth {
                provider_id: SearchProviderId::Everything,
                state: SearchProviderHealthState::Ready,
                reason_code: None,
                message: None,
            },
        };

        assert!(state.is_fresh(state.refreshed_at + Duration::from_secs(5)));
        assert!(!state.is_fresh(state.refreshed_at + Duration::from_secs(60)));
    }

    #[test]
    fn simple_name_request_keeps_full_path_and_content_search_off() {
        let request = everything_request("jnev1", 10);

        assert_eq!(
            classify_everything_query("jnev1"),
            EverythingQueryMode::SimpleName
        );
        assert_eq!(request.query, "jnev1");
        assert_eq!(request.max_results, 35);
        assert!(!request.full_path_search);
        assert!(!request.content_search_enabled);
        assert_eq!(request.sort, EverythingSortMode::NameAsc);
    }

    #[test]
    fn path_like_request_enables_full_path_search_only_for_paths() {
        for query in [
            r"C:\dev",
            "C:/dev",
            r".\src",
            "~/Downloads",
            r"\\server\share",
        ] {
            let request = everything_request(query, 10);

            assert_eq!(
                classify_everything_query(query),
                EverythingQueryMode::PathLike
            );
            assert!(request.full_path_search, "{query}");
            assert!(!request.content_search_enabled);
            assert_eq!(request.sort, EverythingSortMode::PathAsc);
        }
    }

    #[test]
    fn folder_navigation_queries_stay_name_fast_but_boost_folders() {
        let request = everything_request("dev", 10);
        let dev_root = EverythingSdkRawResult {
            full_path: PathBuf::from(r"C:\dev"),
            kind: EverythingSdkResultKind::Folder,
            run_count: 0,
            highlighted_file_name: Some("*dev*".to_string()),
        };
        let dev_notes = EverythingSdkRawResult {
            full_path: PathBuf::from(r"C:\notes\dev.txt"),
            kind: EverythingSdkResultKind::File,
            run_count: 20,
            highlighted_file_name: Some("*dev*.txt".to_string()),
        };

        let folder =
            map_sdk_result_for_mode(&dev_root, EverythingQueryMode::FolderNavigation, "dev");
        let file =
            map_sdk_result_for_mode(&dev_notes, EverythingQueryMode::FolderNavigation, "dev");

        assert_eq!(
            classify_everything_query("dev"),
            EverythingQueryMode::FolderNavigation
        );
        assert!(!request.full_path_search);
        assert!(!request.content_search_enabled);
        assert!(folder.score > file.score);
        assert_eq!(folder.title_highlight_data, vec![0, 3]);
    }

    #[test]
    fn app_like_queries_use_run_count_sort_without_content_search() {
        for query in ["spotify", "vs code", "code.exe"] {
            let request = everything_request(query, 20);

            assert_eq!(
                classify_everything_query(query),
                EverythingQueryMode::AppLike
            );
            assert!(!request.full_path_search);
            assert!(!request.content_search_enabled);
            assert_eq!(request.sort, EverythingSortMode::RunCountDesc);
        }
    }

    #[test]
    fn search_everything_records_direct_sdk_latency_with_injected_runner() {
        let run = search_with_stub_sdk(
            r"C:\dev",
            1,
            u64::MAX,
            |_, request| {
                assert!(request.full_path_search);
                assert_eq!(request.sort, EverythingSortMode::PathAsc);
                std::thread::sleep(Duration::from_millis(6));
                Ok(vec![EverythingSdkRawResult {
                    full_path: PathBuf::from(r"C:\dev"),
                    kind: EverythingSdkResultKind::Folder,
                    run_count: 2,
                    highlighted_file_name: None,
                }])
            },
            |_| true,
        );

        assert!(run.sdk_latency_ms.is_some());
        assert!(run.sdk_latency_ms.unwrap() >= 5.0);
        assert_eq!(run.results.len(), 1);
    }

    #[test]
    fn simple_name_query_returns_rows_without_path_mode() {
        let run = search_with_stub_sdk(
            "jnev1",
            5,
            u64::MAX,
            |_, request| {
                assert_eq!(request.query, "jnev1");
                assert!(!request.full_path_search);
                assert_eq!(request.sort, EverythingSortMode::NameAsc);
                Ok(vec![EverythingSdkRawResult {
                    full_path: PathBuf::from(r"C:\Users\jnev1"),
                    kind: EverythingSdkResultKind::Folder,
                    run_count: 1,
                    highlighted_file_name: Some("*jnev1*".to_string()),
                }])
            },
            |_| true,
        );

        assert_eq!(run.results.len(), 1);
        assert_eq!(run.results[0].provider_id, SearchProviderId::Everything);
        assert_eq!(run.results[0].kind, SearchResultKind::Folder);
    }

    #[test]
    fn everything_request_limit_is_bounded_to_display_plus_overfetch() {
        assert_eq!(bounded_everything_limit(1), 26);
        assert_eq!(bounded_everything_limit(50), 75);
        assert_eq!(bounded_everything_limit(500), 200);
    }

    #[test]
    fn detection_health_prefers_cached_sdk_ready_path() {
        let health = health_from_detection(&EverythingDetection {
            dll_path: Some(PathBuf::from(r"C:\Everything64.dll")),
            installed_exe_path: None,
            process_running: true,
            service_running: true,
        });

        assert_eq!(health.provider_id, SearchProviderId::Everything);
        assert_eq!(health.state, SearchProviderHealthState::Ready);
    }

    #[test]
    fn maps_everything_sdk_rows_to_new_contract_rows() {
        let result = map_sdk_result_for_mode(
            &EverythingSdkRawResult {
                full_path: PathBuf::from(r"C:\dev"),
                kind: EverythingSdkResultKind::Folder,
                run_count: 3,
                highlighted_file_name: None,
            },
            EverythingQueryMode::SimpleName,
            "dev",
        );

        assert_eq!(result.provider_id, SearchProviderId::Everything);
        assert_eq!(result.kind, SearchResultKind::Folder);
        assert!(matches!(
            result.action,
            SearchResultAction::OpenFolder { .. }
        ));
        assert!(result.score >= 880);
    }

    #[test]
    fn phase4_everything_keeps_overfetch_rows_for_canonical_rerank() {
        let run = search_with_stub_sdk(
            "dev",
            50,
            120,
            |_, request| {
                assert_eq!(request.max_results, 75);
                let mut rows = (0..60)
                    .map(|index| EverythingSdkRawResult {
                        full_path: PathBuf::from(format!(r"C:\noise\dev-noise-{index}.txt")),
                        kind: EverythingSdkResultKind::File,
                        run_count: 1,
                        highlighted_file_name: None,
                    })
                    .collect::<Vec<_>>();
                rows.push(EverythingSdkRawResult {
                    full_path: PathBuf::from(r"C:\dev"),
                    kind: EverythingSdkResultKind::Folder,
                    run_count: 20,
                    highlighted_file_name: None,
                });
                Ok(rows)
            },
            |_| true,
        );

        assert!(run
            .results
            .iter()
            .any(|row| row.record_key == "everything:folder:c:\\dev"));
        assert!(run.results.len() > 50);
    }

    #[test]
    fn phase4_everything_mapping_stays_bounded_to_approved_overfetch_cap() {
        let run = search_with_stub_sdk(
            "dev",
            50,
            120,
            |_, request| {
                assert_eq!(request.max_results, 75);
                Ok((0..250)
                    .map(|index| EverythingSdkRawResult {
                        full_path: PathBuf::from(format!(r"C:\dev\bounded-{index}.txt")),
                        kind: EverythingSdkResultKind::File,
                        run_count: 1,
                        highlighted_file_name: None,
                    })
                    .collect())
            },
            |_| true,
        );

        assert_eq!(run.results.len(), 75);
    }

    #[test]
    fn compresses_everything_highlight_indexes_into_span_pairs() {
        assert_eq!(
            compress_highlight_indexes(vec![0, 1, 3, 4, 5]),
            vec![0, 2, 3, 3]
        );
    }

    #[test]
    fn highlighted_file_name_markers_become_span_pairs() {
        assert_eq!(parse_everything_highlight_indexes("*dev*.txt"), vec![0, 3]);
        assert_eq!(
            parse_everything_highlight_indexes("*Visual* *Studio* Code"),
            vec![0, 6, 7, 6]
        );
        assert_eq!(
            parse_everything_highlight_indexes("literal ** star"),
            Vec::<usize>::new()
        );
    }
}
