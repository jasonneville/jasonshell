//! Lane A (SB-03 query deadline, SB-08 health) acceptance tests. RED until the seam below exists.
//!
//! PROPOSED SEAM (all in `providers/everything.rs`, `pub(crate)`):
//!
//! ```ignore
//! pub(crate) const EVERYTHING_QUERY_DEADLINE: Duration;            // 250..=400 ms, production default
//! pub(crate) struct EverythingDetection {                          // existing struct, now pub(crate) + pub(crate) fields
//!     pub(crate) dll_path: Option<PathBuf>,
//!     pub(crate) installed_exe_path: Option<PathBuf>,
//!     pub(crate) process_running: bool,
//!     pub(crate) service_running: bool,
//! }
//! pub(crate) type EverythingQueryFn =
//!     Arc<dyn Fn(&Path, &EverythingSdkRequest) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> + Send + Sync>;
//! pub(crate) type EverythingDetectFn = Arc<dyn Fn() -> EverythingDetection + Send + Sync>;
//!
//! pub(crate) struct EverythingRuntime { /* health cache + replaceable query worker thread */ }
//! impl EverythingRuntime {
//!     pub(crate) fn new(detect: EverythingDetectFn, query: EverythingQueryFn) -> Self; // spawns/does NOTHING blocking
//!     /// Runs `detect` on the CALLING thread and stores health + dll path. Production calls this only from a
//!     /// background refresher thread / timer / after an IPC error. Never from `search`.
//!     pub(crate) fn refresh_health_blocking(&self);
//!     /// Non-blocking cached snapshot.
//!     pub(crate) fn health_snapshot(&self) -> SearchProviderHealth;
//!     /// Query path. MUST NOT call `detect` on the calling thread and MUST return within ~`deadline` + slack
//!     /// even if detect or the SDK hangs. SDK call runs on a dedicated worker; on timeout the worker is
//!     /// abandoned/replaced and its late reply is discarded.
//!     pub(crate) fn search(&self, query: &str, limit: usize, sequence: u64, deadline: Duration,
//!                          is_latest: &(dyn Fn(u64) -> bool + Send + Sync)) -> EverythingSearchRun;
//! }
//! ```
//! `EverythingSearchRun` gains `pub(crate) query_succeeded: bool` (SDK returned Ok, even with zero rows).
//! `test_everything_run` keeps its 4-arg signature (query_succeeded = false); add
//! `test_everything_run_with_outcome(results, timing, health, sdk_latency_ms, query_succeeded)`.
//! `SearchProviderReasonCode` gains `Timeout` (serde camelCase "timeout"; regenerate specta/TS bindings).
//! Timeout health: state Degraded, reason Timeout, message containing "timed out".
//! `search/mod.rs`: Error phase only when health != Ready AND !run.query_succeeded.

use crate::search::contracts::{
    SearchProgressPhase, SearchProviderCacheState, SearchProviderHealthState, SearchProviderId,
    SearchProviderReasonCode, SearchProviderTiming, SearchQueryRequest,
};
use crate::search::providers::everything::{
    test_everything_run_with_outcome, EverythingDetection, EverythingRuntime,
    EVERYTHING_QUERY_DEADLINE,
};
use crate::search_sources::everything_ffi::{
    EverythingSdkError, EverythingSdkRawResult, EverythingSdkResultKind,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

const TEST_DEADLINE: Duration = Duration::from_millis(60);
const SLACK: Duration = Duration::from_millis(300);

fn always_latest() -> &'static (dyn Fn(u64) -> bool + Send + Sync) {
    &|_| true
}

fn detection(process: bool, service: bool, dll: bool, installed: bool) -> EverythingDetection {
    EverythingDetection {
        dll_path: dll.then(|| PathBuf::from(r"C:\Everything64.dll")),
        installed_exe_path: installed.then(|| PathBuf::from(r"C:\Everything.exe")),
        process_running: process,
        service_running: service,
    }
}

fn row(path: &str) -> EverythingSdkRawResult {
    EverythingSdkRawResult {
        full_path: PathBuf::from(path),
        kind: EverythingSdkResultKind::File,
        run_count: 0,
        highlighted_file_name: None,
    }
}

fn runtime_with(
    det: EverythingDetection,
    query: impl Fn() -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> + Send + Sync + 'static,
) -> EverythingRuntime {
    let rt = EverythingRuntime::new(Arc::new(move || det.clone()), Arc::new(move |_, _| query()));
    rt.refresh_health_blocking();
    rt
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < limit, "timed out waiting for {what}");
        thread::yield_now();
    }
}

/// Query fn whose FIRST call blocks until `release()`; later calls return `later`.
struct HangFirst {
    gate: Mutex<Receiver<()>>,
    release: Sender<()>,
    calls: AtomicUsize,
    finished: AtomicUsize,
}
impl HangFirst {
    fn new() -> Arc<Self> {
        let (release, gate) = channel();
        Arc::new(Self {
            gate: Mutex::new(gate),
            release,
            calls: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
        })
    }
    fn query(&self, later: &str) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let out = if n == 0 {
            let _ = self.gate.lock().unwrap().recv();
            vec![row(r"C:\stale\stale-reply.txt")]
        } else {
            vec![row(later)]
        };
        self.finished.fetch_add(1, Ordering::SeqCst);
        Ok(out)
    }
    fn release(&self) {
        let _ = self.release.send(());
    }
}

fn hang_runtime(h: &Arc<HangFirst>) -> EverythingRuntime {
    let h = Arc::clone(h);
    runtime_with(detection(true, true, true, true), move || {
        h.query(r"C:\fresh\fresh-reply.txt")
    })
}

// ---------- SB-03: deadline ----------

#[test]
fn sb03_production_deadline_constant_is_in_audit_range() {
    assert!(EVERYTHING_QUERY_DEADLINE >= Duration::from_millis(250));
    assert!(EVERYTHING_QUERY_DEADLINE <= Duration::from_millis(400));
}

#[test]
fn sb03_deadline_exceeded_returns_no_rows_degraded_timeout_within_slack() {
    let hang = HangFirst::new();
    let rt = hang_runtime(&hang);

    let started = Instant::now();
    let run = rt.search("spotify", 10, 1, TEST_DEADLINE, always_latest());
    let elapsed = started.elapsed();

    assert!(
        elapsed >= TEST_DEADLINE,
        "returned before deadline: {elapsed:?}"
    );
    assert!(
        elapsed < TEST_DEADLINE + SLACK,
        "blocked past deadline: {elapsed:?}"
    );
    assert!(run.results.is_empty());
    assert!(!run.query_succeeded);
    assert_eq!(run.health.state, SearchProviderHealthState::Degraded);
    assert_eq!(
        run.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );
    assert!(run
        .health
        .message
        .as_deref()
        .unwrap_or_default()
        .to_lowercase()
        .contains("timed out"));
    assert_eq!(run.timing.provider_id, SearchProviderId::Everything);
    assert!(!run.timing.discarded_as_stale, "timeout is not staleness");
    assert_eq!(
        rt.health_snapshot().reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );
    hang.release();
}

#[test]
fn sb03_hung_sdk_short_circuits_followups_then_recovers_when_call_returns() {
    // REVISED by coordinator (#3): the SDK is process-global/serialized, so while an ABANDONED call is still
    // inside it, follow-up searches must fail fast (zero query() calls) instead of dispatching into a busy SDK.
    let hang = HangFirst::new();
    let rt = hang_runtime(&hang);

    let first = rt.search("one", 10, 1, TEST_DEADLINE, always_latest());
    assert_eq!(
        first.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );
    assert_eq!(hang.calls.load(Ordering::SeqCst), 1);

    for seq in 2..=4 {
        let started = Instant::now();
        let run = rt.search("two", 10, seq, Duration::from_millis(350), always_latest());
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "follow-up not fail-fast: {:?}",
            started.elapsed()
        );
        assert!(run.results.is_empty());
        assert!(!run.query_succeeded);
        assert_eq!(run.health.state, SearchProviderHealthState::Degraded);
        assert_eq!(
            run.health.reason_code,
            Some(SearchProviderReasonCode::Timeout)
        );
        assert_eq!(
            hang.calls.load(Ordering::SeqCst),
            1,
            "short-circuit must not call query()"
        );
    }

    hang.release();
    wait_until(
        "abandoned call to return and next search to dispatch",
        || {
            rt.search("two", 10, 9, Duration::from_millis(500), always_latest())
                .query_succeeded
        },
    );
    assert_eq!(
        hang.calls.load(Ordering::SeqCst),
        2,
        "exactly one dispatch after recovery"
    );
    assert_eq!(rt.health_snapshot().state, SearchProviderHealthState::Ready);
}

#[test]
fn sb03_stale_reply_after_timeout_is_discarded() {
    let hang = HangFirst::new();
    let rt = hang_runtime(&hang);

    let first = rt.search("one", 10, 1, TEST_DEADLINE, always_latest());
    assert!(first.results.is_empty());
    assert_eq!(
        rt.health_snapshot().state,
        SearchProviderHealthState::Degraded
    );

    // Late reply arrives after the caller already gave up.
    hang.release();
    wait_until("hung query to finish", || {
        hang.finished.load(Ordering::SeqCst) == 1
    });

    // Late success must not upgrade health or leak rows into later results.
    let snap = rt.health_snapshot();
    assert_eq!(snap.state, SearchProviderHealthState::Degraded);
    assert_eq!(snap.reason_code, Some(SearchProviderReasonCode::Timeout));

    let mut next = None;
    wait_until("next search to dispatch normally", || {
        let run = rt.search("two", 10, 2, Duration::from_millis(500), always_latest());
        let ok = run.query_succeeded;
        if ok {
            next = Some(run);
        }
        ok
    });
    assert_eq!(
        next.unwrap()
            .results
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        vec!["fresh-reply"],
        "stale-reply row leaked"
    );
}

#[test]
fn sb03_stale_sequence_at_entry_never_enters_sdk() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let rt = runtime_with(detection(true, true, true, true), move || {
        c.fetch_add(1, Ordering::SeqCst);
        Ok(vec![])
    });
    let run = rt.search("x", 10, 1, TEST_DEADLINE, &|_| false);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(run.timing.discarded_as_stale);
    assert!(run.results.is_empty());
}

// ---------- SB-08: health ----------

#[test]
fn sb08_process_running_without_service_is_ready() {
    let rt = runtime_with(detection(true, false, true, true), || Ok(vec![]));
    let health = rt.health_snapshot();
    assert_eq!(health.state, SearchProviderHealthState::Ready);
    assert_eq!(health.reason_code, None);
}

#[test]
fn sb08_regression_process_not_running_sdk_missing_and_not_installed() {
    let stopped = runtime_with(detection(false, false, true, true), || Ok(vec![]));
    assert_eq!(
        stopped.health_snapshot().state,
        SearchProviderHealthState::Degraded
    );
    assert_eq!(
        stopped.health_snapshot().reason_code,
        Some(SearchProviderReasonCode::IpcUnavailable)
    );

    let no_install = runtime_with(detection(false, false, true, false), || Ok(vec![]));
    assert_eq!(
        no_install.health_snapshot().state,
        SearchProviderHealthState::Unavailable
    );

    let no_sdk = runtime_with(detection(true, true, false, true), || Ok(vec![]));
    assert_eq!(
        no_sdk.health_snapshot().state,
        SearchProviderHealthState::Degraded
    );
    assert_eq!(
        no_sdk.health_snapshot().reason_code,
        Some(SearchProviderReasonCode::SdkMissing)
    );
}

#[test]
fn sb08_successful_query_upgrades_degraded_to_ready() {
    // Process running (so SDK is attempted) but detection says Degraded via stopped process.
    let rt = runtime_with(detection(false, false, true, true), || {
        Ok(vec![row(r"C:\a\alpha.txt")])
    });
    assert_eq!(
        rt.health_snapshot().state,
        SearchProviderHealthState::Degraded
    );

    let run = rt.search("alpha", 10, 1, TEST_DEADLINE, always_latest());

    assert!(run.query_succeeded);
    assert_eq!(run.results.len(), 1);
    assert_eq!(run.health.state, SearchProviderHealthState::Ready);
    assert_eq!(rt.health_snapshot().state, SearchProviderHealthState::Ready);
}

#[test]
fn sb08_zero_row_success_with_degraded_detection_reports_ready_and_succeeded() {
    let rt = runtime_with(detection(false, false, true, true), || Ok(vec![]));
    let run = rt.search("nomatch", 10, 1, TEST_DEADLINE, always_latest());
    assert!(run.results.is_empty());
    assert!(run.query_succeeded);
    assert_eq!(run.health.state, SearchProviderHealthState::Ready);
}

#[test]
fn sb08_sdk_error_degrades_with_provider_error_and_is_not_success() {
    let rt = runtime_with(detection(true, true, true, true), || {
        Err(EverythingSdkError::QueryFailed("boom".to_string()))
    });
    let run = rt.search("x", 10, 1, TEST_DEADLINE, always_latest());
    assert!(!run.query_succeeded);
    assert!(run.results.is_empty());
    assert_eq!(run.health.state, SearchProviderHealthState::Degraded);
    assert_eq!(
        run.health.reason_code,
        Some(SearchProviderReasonCode::ProviderError)
    );
}

#[test]
fn sb08_search_never_runs_health_detection_on_query_thread() {
    let detect_threads: Arc<Mutex<Vec<ThreadId>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&detect_threads);
    let rt = EverythingRuntime::new(
        Arc::new(move || {
            seen.lock().unwrap().push(thread::current().id());
            detection(true, true, true, true)
        }),
        Arc::new(|_, _| Ok(vec![row(r"C:\a\alpha.txt")])),
    );
    rt.refresh_health_blocking(); // explicit prime; recorded as the test thread
    let primed_calls = detect_threads.lock().unwrap().len();
    assert_eq!(primed_calls, 1);

    for seq in 1..=10 {
        let _ = rt.search("alpha", 10, seq, TEST_DEADLINE, always_latest());
    }
    assert_eq!(
        detect_threads.lock().unwrap().len(),
        primed_calls,
        "search() re-ran health detection inline"
    );
}

#[test]
fn sb08_unprimed_search_does_not_block_on_slow_detection() {
    // detect hangs like a slow sc.exe; the query path must not wait for it.
    let (release, gate) = channel::<()>();
    let gate = Mutex::new(gate);
    let started_flag = Arc::new(AtomicBool::new(false));
    let sf = Arc::clone(&started_flag);
    let rt = EverythingRuntime::new(
        Arc::new(move || {
            sf.store(true, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv();
            detection(true, true, true, true)
        }),
        Arc::new(|_, _| Ok(vec![])),
    );

    let started = Instant::now();
    let run = rt.search("alpha", 10, 1, TEST_DEADLINE, always_latest());
    assert!(
        started.elapsed() < TEST_DEADLINE + SLACK,
        "query path waited on health detection"
    );
    assert!(run.results.is_empty());
    let _ = release.send(()); // unblock any background refresher so the test exits cleanly
}

// ---------- search/mod.rs phase handling ----------

fn everything_timing() -> SearchProviderTiming {
    SearchProviderTiming {
        provider_id: SearchProviderId::Everything,
        started_at: crate::search::contracts::iso_now(),
        ended_at: Some(crate::search::contracts::iso_now()),
        duration_ms: 0.0,
        cache: SearchProviderCacheState::Miss,
        cache_age_ms: None,
        result_count: 0,
        applied: true,
        discarded_as_stale: false,
    }
}

fn health(
    state: SearchProviderHealthState,
    reason: Option<SearchProviderReasonCode>,
    msg: &str,
) -> crate::search::contracts::SearchProviderHealth {
    crate::search::contracts::SearchProviderHealth {
        provider_id: SearchProviderId::Everything,
        state,
        reason_code: reason,
        message: Some(msg.to_string()),
    }
}

fn run_engine(
    seq: u64,
    everything: crate::search::providers::everything::EverythingSearchRun,
) -> (
    Vec<crate::search::contracts::SearchProgressPayload>,
    crate::search::contracts::SearchEngineResponse,
) {
    let mut phases = Vec::new();
    let response = crate::search::run_search_engine_with_inputs(
        SearchQueryRequest::new("display settings", seq),
        &crate::search::SearchProviderInputs::default(),
        |p| phases.push(p),
        move |_, _| everything.clone(),
    );
    (phases, response)
}

#[test]
fn sb08_zero_rows_degraded_but_query_succeeded_is_not_error_phase() {
    let (phases, response) = run_engine(
        9001,
        test_everything_run_with_outcome(
            Vec::new(),
            everything_timing(),
            health(
                SearchProviderHealthState::Degraded,
                Some(SearchProviderReasonCode::IpcUnavailable),
                "stale degraded detection",
            ),
            Some(3.0),
            true,
        ),
    );
    assert!(
        phases.iter().all(|p| p.phase != SearchProgressPhase::Error),
        "successful zero-row Everything query must not emit Error"
    );
    assert_eq!(
        phases.last().map(|p| p.phase),
        Some(SearchProgressPhase::Complete)
    );
    assert_eq!(
        response.results.first().map(|r| r.id.as_str()),
        Some("setting:display")
    );
}

#[test]
fn sb03_timeout_run_still_completes_with_local_rows_and_timeout_health() {
    let (phases, response) = run_engine(
        9002,
        test_everything_run_with_outcome(
            Vec::new(),
            everything_timing(),
            health(
                SearchProviderHealthState::Degraded,
                Some(SearchProviderReasonCode::Timeout),
                "Everything query timed out",
            ),
            None,
            false,
        ),
    );
    assert!(
        phases.iter().all(|p| p.phase != SearchProgressPhase::Error),
        "Timeout must not emit an Error phase"
    );
    assert_eq!(
        phases.last().map(|p| p.phase),
        Some(SearchProgressPhase::Complete)
    );
    assert!(response
        .results
        .iter()
        .all(|r| r.provider_id != SearchProviderId::Everything));
    assert_eq!(
        response.results.first().map(|r| r.id.as_str()),
        Some("setting:display")
    );
    assert!(response
        .health
        .iter()
        .any(|h| h.provider_id == SearchProviderId::Everything
            && h.reason_code == Some(SearchProviderReasonCode::Timeout)));
}

// =====================================================================================================
// Review-WARN round (coordinator items 1-7). Additional seams required beyond the header:
//   EverythingRuntime::request_background_refresh(&self)            pub(crate)  on-demand refresh entry
//   EverythingRuntime::spawn_health_refresher(&self, Duration)      pub(crate)  timer loop; must catch detect
//       panics and keep looping; must exit once the runtime is dropped (hold Weak, not Arc, in the loop)
//   refresh_health_blocking / request_background_refresh / timer share ONE in-flight gate: if a detection is
//       already running, the other caller returns without calling detect (never two concurrent detects).
//   IpcUnavailable-triggered refresh is rate limited (~2 s): at most one detection per window.
//   health writes are ordered: an older sequence's outcome never overwrites a newer search's health; and
//       refresh_health_blocking never overwrites a Timeout/busy health while an abandoned SDK call is in flight.
//   Superseded in-flight query must not block the newest query (replace worker / skip stale queued jobs).
//   After a timeout, searches short-circuit (no query() call, Degraded/Timeout) until the abandoned call returns.
//   search/mod.rs: Error phase only when health != Ready && !query_succeeded && reason not in
//       {NotInitialized, Timeout}.
// =====================================================================================================

use std::sync::atomic::AtomicU64;
use std::sync::Condvar;

struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}
impl Gate {
    fn new() -> Self {
        Self {
            open: Mutex::new(false),
            cv: Condvar::new(),
        }
    }
    fn wait(&self) {
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cv.wait(open).unwrap();
        }
    }
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

/// Query fake keyed by the query text: "slow*" blocks on gates[0], "hang*" blocks on gates[1], others return at once.
struct Fake {
    gates: [Gate; 2],
    calls: AtomicUsize,
    finished: AtomicUsize,
}
impl Fake {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            gates: [Gate::new(), Gate::new()],
            calls: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
        })
    }
    fn runtime(self: &Arc<Self>) -> Arc<EverythingRuntime> {
        let fake = Arc::clone(self);
        let rt = EverythingRuntime::new(
            Arc::new(|| detection(true, true, true, true)),
            Arc::new(move |_, request| {
                fake.calls.fetch_add(1, Ordering::SeqCst);
                if request.query.starts_with("slow") {
                    fake.gates[0].wait();
                } else if request.query.starts_with("hang") {
                    fake.gates[1].wait();
                }
                fake.finished.fetch_add(1, Ordering::SeqCst);
                Ok(vec![row(&format!(r"C:\x\{}.txt", request.query))])
            }),
        );
        rt.refresh_health_blocking();
        Arc::new(rt)
    }
}

fn latest_at(latest: &Arc<AtomicU64>) -> impl Fn(u64) -> bool + Send + Sync + 'static {
    let latest = Arc::clone(latest);
    move |seq| seq >= latest.load(Ordering::SeqCst)
}

// ---- 1. phase semantics ----

fn assert_no_error_phase_and_complete(seq: u64, h: crate::search::contracts::SearchProviderHealth) {
    let reason = h.reason_code;
    let (phases, response) = run_engine(
        seq,
        test_everything_run_with_outcome(Vec::new(), everything_timing(), h, None, false),
    );
    assert!(
        phases.iter().all(|p| p.phase != SearchProgressPhase::Error),
        "{reason:?} emitted Error phase"
    );
    assert!(phases
        .iter()
        .any(|p| p.phase == SearchProgressPhase::Provider));
    assert_eq!(
        phases.last().map(|p| p.phase),
        Some(SearchProgressPhase::Complete)
    );
    assert_eq!(
        response.results.first().map(|r| r.id.as_str()),
        Some("setting:display")
    );
    assert!(response
        .health
        .iter()
        .any(|x| x.provider_id == SearchProviderId::Everything && x.reason_code == reason));
}

#[test]
fn phase_not_initialized_does_not_emit_error() {
    assert_no_error_phase_and_complete(
        9003,
        health(
            SearchProviderHealthState::Degraded,
            Some(SearchProviderReasonCode::NotInitialized),
            "Everything health not yet detected",
        ),
    );
}

#[test]
fn phase_timeout_emits_provider_then_complete_not_error() {
    assert_no_error_phase_and_complete(
        9004,
        health(
            SearchProviderHealthState::Degraded,
            Some(SearchProviderReasonCode::Timeout),
            "Everything query timed out after 350 ms",
        ),
    );
}

#[test]
fn phase_real_errors_still_emit_error_then_complete() {
    for (seq, state, reason) in [
        (
            9005,
            SearchProviderHealthState::Degraded,
            SearchProviderReasonCode::ProviderError,
        ),
        (
            9006,
            SearchProviderHealthState::Degraded,
            SearchProviderReasonCode::IpcUnavailable,
        ),
        (
            9007,
            SearchProviderHealthState::Unavailable,
            SearchProviderReasonCode::IpcUnavailable,
        ),
    ] {
        let (phases, response) = run_engine(
            seq,
            test_everything_run_with_outcome(
                Vec::new(),
                everything_timing(),
                health(state, Some(reason), "real failure"),
                None,
                false,
            ),
        );
        assert!(
            phases.iter().any(|p| p.phase == SearchProgressPhase::Error),
            "{reason:?}/{state:?} must still emit Error"
        );
        assert_eq!(
            phases.last().map(|p| p.phase),
            Some(SearchProgressPhase::Complete)
        );
        assert_eq!(
            response.results.first().map(|r| r.id.as_str()),
            Some("setting:display")
        );
    }
}

// ---- 2. health ordering ----

#[test]
fn older_search_late_success_does_not_overwrite_newer_timeout() {
    let fake = Fake::new();
    let rt = fake.runtime();
    let latest = Arc::new(AtomicU64::new(1));

    let (rt1, l1) = (Arc::clone(&rt), latest_at(&latest));
    let older = thread::spawn(move || rt1.search("slow-old", 10, 1, Duration::from_secs(3), &l1));
    wait_until("older query to enter SDK", || {
        fake.calls.load(Ordering::SeqCst) == 1
    });

    latest.store(2, Ordering::SeqCst);
    let newer = rt.search("hang-new", 10, 2, TEST_DEADLINE, &latest_at(&latest));
    assert_eq!(
        newer.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );
    assert_eq!(
        rt.health_snapshot().reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );

    fake.gates[0].open(); // older (now superseded) call returns Ok AFTER the newer search timed out
    let older_run = older.join().unwrap();
    assert!(
        older_run.results.is_empty(),
        "superseded search must not return rows"
    );
    let snap = rt.health_snapshot();
    assert_eq!(
        snap.state,
        SearchProviderHealthState::Degraded,
        "older Ready overwrote newer Timeout"
    );
    assert_eq!(snap.reason_code, Some(SearchProviderReasonCode::Timeout));
    fake.gates[1].open();
}

#[test]
fn background_refresh_does_not_reset_timeout_while_abandoned_call_in_flight() {
    let fake = Fake::new();
    let rt = fake.runtime();
    let run = rt.search("hang-1", 10, 1, TEST_DEADLINE, always_latest());
    assert_eq!(
        run.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );

    rt.refresh_health_blocking(); // detection says all healthy
    let snap = rt.health_snapshot();
    assert_eq!(
        snap.state,
        SearchProviderHealthState::Degraded,
        "refresh reset Timeout to Ready mid-flight"
    );
    assert_eq!(snap.reason_code, Some(SearchProviderReasonCode::Timeout));

    fake.gates[1].open();
    wait_until(
        "refresh to recover health once the abandoned call returned",
        || {
            rt.refresh_health_blocking();
            rt.health_snapshot().state == SearchProviderHealthState::Ready
        },
    );
}

// ---- 5. head-of-line ----

#[test]
fn superseded_slow_query_does_not_make_newest_query_time_out() {
    let fake = Fake::new();
    let rt = fake.runtime();
    let latest = Arc::new(AtomicU64::new(1));

    let (rt1, l1) = (Arc::clone(&rt), latest_at(&latest));
    let older = thread::spawn(move || rt1.search("slow-old", 10, 1, Duration::from_secs(3), &l1));
    wait_until("older query to enter SDK", || {
        fake.calls.load(Ordering::SeqCst) == 1
    });
    latest.store(2, Ordering::SeqCst);

    let started = Instant::now();
    let newest = rt.search(
        "fast",
        10,
        2,
        Duration::from_millis(500),
        &latest_at(&latest),
    );
    assert!(
        newest.query_succeeded,
        "newest query timed out behind a superseded slow one"
    );
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "head-of-line: {:?}",
        started.elapsed()
    );
    assert_eq!(
        newest
            .results
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        vec!["fast"]
    );

    fake.gates[0].open();
    let older_run = older.join().unwrap();
    assert!(older_run.results.is_empty());
    assert!(older_run.timing.discarded_as_stale);
}

// ---- 4. refresh gate / rate limit ----

struct Probe {
    calls: AtomicUsize,
    active: AtomicUsize,
    max_active: AtomicUsize,
    blocking: AtomicBool,
    gate: Gate,
    delay: Duration,
}
impl Probe {
    fn new(blocking: bool, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            blocking: AtomicBool::new(blocking),
            gate: Gate::new(),
            delay,
        })
    }
    fn detect_fn(self: &Arc<Self>) -> crate::search::providers::everything::EverythingDetectFn {
        let p = Arc::clone(self);
        Arc::new(move || {
            p.calls.fetch_add(1, Ordering::SeqCst);
            let now = p.active.fetch_add(1, Ordering::SeqCst) + 1;
            p.max_active.fetch_max(now, Ordering::SeqCst);
            if p.blocking.load(Ordering::SeqCst) {
                p.gate.wait();
            }
            if !p.delay.is_zero() {
                thread::sleep(p.delay); // simulates slow sc.exe; not a synchronisation sleep
            }
            p.active.fetch_sub(1, Ordering::SeqCst);
            detection(true, true, true, true)
        })
    }
}

/// Condition must hold for the whole window (negative assertion); bounded, no fixed sleep.
fn holds_for(window: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + window;
    while Instant::now() < end {
        if !cond() {
            return false;
        }
        thread::yield_now();
    }
    true
}

#[test]
fn timer_and_on_demand_refresh_share_one_in_flight_detection() {
    let probe = Probe::new(true, Duration::ZERO);
    let rt = Arc::new(EverythingRuntime::new(
        probe.detect_fn(),
        Arc::new(|_, _| Ok(vec![])),
    ));

    let rt_timer = Arc::clone(&rt);
    let timer = thread::spawn(move || rt_timer.refresh_health_blocking()); // stands in for the timer tick
    wait_until("timer detection to start", || {
        probe.calls.load(Ordering::SeqCst) == 1
    });

    for _ in 0..3 {
        rt.request_background_refresh();
    }
    assert!(
        holds_for(Duration::from_millis(100), || probe
            .calls
            .load(Ordering::SeqCst)
            == 1
            && probe.max_active.load(Ordering::SeqCst) == 1),
        "concurrent detection started while one was in flight"
    );
    probe.gate.open();
    timer.join().unwrap();
}

#[test]
fn repeated_ipc_unavailable_errors_trigger_at_most_one_detection_per_window() {
    let probe = Probe::new(false, Duration::from_millis(5));
    let rt = EverythingRuntime::new(
        probe.detect_fn(),
        Arc::new(|_, _| Err(EverythingSdkError::IpcUnavailable)),
    );
    rt.refresh_health_blocking(); // prime: detection #1
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    let mut seq = 0;
    let window = Instant::now() + Duration::from_millis(150);
    while Instant::now() < window {
        seq += 1;
        let run = rt.search(
            "alpha",
            10,
            seq,
            Duration::from_millis(200),
            always_latest(),
        );
        assert_eq!(
            run.health.reason_code,
            Some(SearchProviderReasonCode::IpcUnavailable)
        );
    }
    assert!(seq > 3, "test must issue several IPC-failing searches");
    assert!(
        probe.calls.load(Ordering::SeqCst) <= 2,
        "IPC errors caused {} detections in <2 s (max prime + 1)",
        probe.calls.load(Ordering::SeqCst)
    );
}

// ---- 7. timer loop survives detect panic ----

#[test]
fn health_timer_survives_detect_panic_and_stops_when_runtime_dropped() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let rt = EverythingRuntime::new(
        Arc::new(move || {
            if c.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("detect exploded (test-induced)");
            }
            detection(true, true, true, true)
        }),
        Arc::new(|_, _| Ok(vec![])),
    );
    rt.spawn_health_refresher(Duration::from_millis(10));

    wait_until("timer to keep refreshing after the panic", || {
        calls.load(Ordering::SeqCst) >= 3
    });
    wait_until("health to become Ready from a later tick", || {
        rt.health_snapshot().state == SearchProviderHealthState::Ready
    });

    drop(rt);
    // Allow one in-flight tick to finish, then the loop must be gone (Weak upgrade fails).
    let settle = Instant::now() + Duration::from_millis(100);
    while Instant::now() < settle {
        thread::yield_now();
    }
    let after_drop = calls.load(Ordering::SeqCst);
    assert!(
        holds_for(Duration::from_millis(100), || calls.load(Ordering::SeqCst)
            == after_drop),
        "refresher kept running after runtime drop"
    );
}

// =====================================================================================================
// Round 3: shared test support (N5), continuous typing (N1), worker cap (N2), busy mapping (N3).
// Additional production seams required:
//   EVERYTHING_MAX_LIVE_WORKERS: usize = 4                      pub(crate) const
//   EverythingRuntime::live_workers(&self) -> usize             pub(crate): workers whose SDK call is still running
//   Job-age rule: a prior call (abandoned OR merely superseded) that has been running longer than the search
//       deadline short-circuits the next search (no query(), fast Degraded/Timeout), even if never abandoned.
//   Worker cap: at EVERYTHING_MAX_LIVE_WORKERS live workers, search fails fast Degraded/Timeout, no query().
//   Busy mapping: a query fn error QueryFailed(msg) with msg containing "SDK busy" (what
//       everything_ffi::with_serialized_sdk_access returns) maps to reason Timeout (Degraded), not ProviderError.
//   Test observer: runtime must call `crate::search::test_observer::boundary_for(SearchProviderId::Everything)`
//       (cfg(test)) right before sending a job to the worker (after the is_latest entry check), exactly like the
//       legacy `run_query_with_latest_gate` did, so phase3_harness boundary counts stay meaningful.
//   After this lands, the legacy path (search_everything_with*, test_search_everything_with_latest_gate,
//       cached_everything_state, run_query_with_latest_gate, EVERYTHING_QUERY_LOCK, EVERYTHING_STATE,
//       clear_everything_cache_for_test) and the everything.rs tests that use it can be deleted.
// =====================================================================================================

use crate::search::providers::everything::{EverythingSearchRun, EVERYTHING_MAX_LIVE_WORKERS};
use crate::search_sources::everything_ffi::EverythingSdkRequest;
use std::path::Path;

/// Shared helper for golden/phase harnesses: a fresh primed runtime (SDK present, process+service running) with
/// an injected stub SDK, one search at the production deadline. Replaces `test_search_everything_with_latest_gate`.
pub(crate) fn search_with_stub_sdk<R, L>(
    query: &str,
    limit: usize,
    sequence: u64,
    run_query: R,
    is_latest: L,
) -> EverythingSearchRun
where
    R: Fn(&Path, &EverythingSdkRequest) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError>
        + Send
        + Sync
        + 'static,
    L: Fn(u64) -> bool + Send + Sync,
{
    let rt = EverythingRuntime::new(
        Arc::new(|| detection(true, true, true, true)),
        Arc::new(run_query),
    );
    rt.refresh_health_blocking();
    rt.search(
        query,
        limit,
        sequence,
        EVERYTHING_QUERY_DEADLINE,
        &is_latest,
    )
}

#[test]
fn stub_sdk_helper_returns_rows_ready_health_and_honours_stale_gate() {
    let run = search_with_stub_sdk(
        "alpha",
        10,
        1,
        |_, _| Ok(vec![row(r"C:\a\alpha.txt")]),
        |_| true,
    );
    assert_eq!(run.results.len(), 1);
    assert!(run.query_succeeded);
    assert_eq!(run.health.state, SearchProviderHealthState::Ready);

    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let stale = search_with_stub_sdk(
        "alpha",
        10,
        1,
        move |_, _| {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(vec![])
        },
        |_| false,
    );
    assert!(stale.timing.discarded_as_stale);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn n1_hung_sdk_during_continuous_typing_short_circuits_without_any_abandon() {
    let fake = Fake::new();
    let rt = fake.runtime();
    let latest = Arc::new(AtomicU64::new(1));

    // seq 1 enters the SDK, then the user types again before any deadline: it is superseded, never abandoned.
    let (rt1, l1) = (Arc::clone(&rt), latest_at(&latest));
    let first = thread::spawn(move || rt1.search("slow-1", 10, 1, TEST_DEADLINE, &l1));
    wait_until("first query to enter SDK", || {
        fake.calls.load(Ordering::SeqCst) == 1
    });
    latest.store(2, Ordering::SeqCst);
    let first_run = first.join().unwrap();
    assert!(
        first_run.timing.discarded_as_stale,
        "precondition: superseded, not timed out"
    );

    // The superseded call keeps running past the deadline.
    let aged = Instant::now() + TEST_DEADLINE + Duration::from_millis(20);
    while Instant::now() < aged {
        thread::yield_now();
    }

    let started = Instant::now();
    let next = rt.search("x", 10, 2, TEST_DEADLINE, &latest_at(&latest));
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "not fail-fast: {:?}",
        started.elapsed()
    );
    assert!(!next.query_succeeded);
    assert!(next.results.is_empty());
    assert_eq!(next.health.state, SearchProviderHealthState::Degraded);
    assert_eq!(
        next.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );
    assert_eq!(
        fake.calls.load(Ordering::SeqCst),
        1,
        "short-circuit must not call query()"
    );
    fake.gates[0].open();
}

#[test]
fn n2_live_worker_count_never_exceeds_cap_and_cap_fails_fast() {
    let fake = Fake::new();
    let rt = fake.runtime();
    let latest = Arc::new(AtomicU64::new(0));
    let mut runs = Vec::new();

    for seq in 1..=(EVERYTHING_MAX_LIVE_WORKERS as u64 + 4) {
        latest.store(seq, Ordering::SeqCst); // supersedes the previous in-flight search
        let (rt_i, l_i) = (Arc::clone(&rt), latest_at(&latest));
        let before = fake.calls.load(Ordering::SeqCst);
        let handle = thread::spawn(move || {
            let started = Instant::now();
            let run = rt_i.search(
                &format!("slow-{seq}"),
                10,
                seq,
                Duration::from_secs(5),
                &l_i,
            );
            (run, started.elapsed())
        });
        wait_until("search to dispatch or fail fast", || {
            fake.calls.load(Ordering::SeqCst) > before || handle.is_finished()
        });
        assert!(
            rt.live_workers() <= EVERYTHING_MAX_LIVE_WORKERS,
            "live workers {} > cap at seq {seq}",
            rt.live_workers()
        );
        runs.push((seq, handle));
    }
    assert!(
        fake.calls.load(Ordering::SeqCst) <= EVERYTHING_MAX_LIVE_WORKERS,
        "query() calls beyond the cap"
    );

    // Newest search (seq > cap) is at cap: it must have failed fast with busy/Timeout health.
    let (_, newest) = runs.pop().unwrap();
    let (run, elapsed) = newest.join().unwrap();
    assert!(
        elapsed < Duration::from_millis(200),
        "at-cap search not fail-fast: {elapsed:?}"
    );
    assert!(!run.query_succeeded);
    assert_eq!(
        run.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );

    fake.gates[0].open();
    wait_until("all workers to drain", || rt.live_workers() == 0);
    for (_, handle) in runs {
        let _ = handle.join();
    }
}

#[test]
fn n3_sdk_busy_lock_wait_error_maps_to_timeout_not_provider_error() {
    let rt = runtime_with(detection(true, true, true, true), || {
        Err(EverythingSdkError::QueryFailed(
            "Everything SDK busy: a previous query is still running".to_string(),
        ))
    });
    let run = rt.search("x", 10, 1, TEST_DEADLINE, always_latest());
    assert!(!run.query_succeeded);
    assert_eq!(run.health.state, SearchProviderHealthState::Degraded);
    assert_eq!(
        run.health.reason_code,
        Some(SearchProviderReasonCode::Timeout)
    );

    // End to end: that health must not produce an Error phase.
    let (phases, _) = run_engine(
        9010,
        test_everything_run_with_outcome(
            Vec::new(),
            everything_timing(),
            run.health.clone(),
            None,
            false,
        ),
    );
    assert!(phases.iter().all(|p| p.phase != SearchProgressPhase::Error));
}
