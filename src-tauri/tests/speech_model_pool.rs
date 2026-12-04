//! Tier 3 item 1 (lazy speech model): behaviour contract for the generic model pool.
//!
//! ParakeetTDT cannot be built without model files, so the load/idle/lease state machine
//! lives in a pure module `src-tauri/src/speech_model_pool.rs` that is generic over the
//! model type `M`. `speech_runtime` instantiates `ModelPool<parakeet_rs::ParakeetTDT>`;
//! these tests instantiate it with a probe type. The module must not depend on tauri or
//! on any other crate module (it is included here with `#[path]`).
//!
//! RED state: `src/speech_model_pool.rs` does not exist yet, so this file fails to compile.
//!
//! # Seam contract (exact signatures the fixer must provide, `pub(crate)` visibility)
//!
//! ```ignore
//! pub(crate) trait PoolClock: Send + Sync { fn now(&self) -> Duration; } // monotonic
//! pub(crate) struct SystemClock;                  // impl PoolClock over Instant
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub(crate) enum FailureKind { Missing, Failed } // Missing = files absent/invalid layout
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub(crate) enum PoolState { NotLoaded, Loading, Ready, InUse, Failed(FailureKind) }
//! #[derive(Debug)] pub(crate) struct LoadTicket { /* epoch captured at begin_load */ }
//! pub(crate) enum LoadDecision { Start(LoadTicket), AlreadyLoading, AlreadyLoaded, ShuttingDown }
//! pub(crate) enum FinishOutcome<M> { Installed, Stale(Retired<M>) } // stale: epoch moved
//! #[must_use] pub(crate) struct Retired<M>(Option<M>); // model removed from the pool;
//!     // dropping it drops the model. The pool itself never drops a model it removed
//!     // under its lock: it hands it back (or drops after unlocking, see below).
//! impl<M> Retired<M> { pub(crate) fn is_empty(&self) -> bool }
//! #[derive(Debug, PartialEq, Eq)]
//! pub(crate) enum AcquireError { NotLoaded, Busy, Timeout, Cancelled, Shutdown, LoadFailed(FailureKind) }
//! pub(crate) struct AcquireWait<'a> { pub deadline: Option<Instant>, pub cancelled: &'a (dyn Fn() -> bool + Sync) }
//!
//! pub(crate) struct ModelPool<M> { /* ONE Mutex + Condvar; state() takes that Mutex */ }
//! impl<M: Send + 'static> ModelPool<M> {
//!     pub(crate) fn new(clock: Arc<dyn PoolClock>) -> Arc<Self>;     // starts NotLoaded
//!     pub(crate) fn state(&self) -> PoolState;
//!     pub(crate) fn epoch(&self) -> u64;                             // bumped by install/invalidate/shutdown
//!     /// NotLoaded|Failed -> Loading (retry allowed from Failed) and Start(ticket);
//!     /// Loading -> AlreadyLoading; Ready|InUse -> AlreadyLoaded; after shutdown -> ShuttingDown.
//!     pub(crate) fn begin_load(&self) -> LoadDecision;
//!     /// Ok(model): epoch matches -> Ready, last_used = clock.now(), wake waiters.
//!     /// Err(kind): epoch matches -> Failed(kind), wake waiters. Epoch moved (install,
//!     /// invalidate, shutdown happened meanwhile) -> state untouched, Stale(retired model).
//!     pub(crate) fn finish_load(&self, ticket: LoadTicket, result: Result<M, FailureKind>) -> FinishOutcome<M>;
//!     /// Ready -> InUse and returns the lease. Loading -> blocks (condvar slices <= 10 ms) until
//!     /// Ready, Failed, NotLoaded, shutdown, cancelled() or deadline. NotLoaded -> Err(NotLoaded),
//!     /// InUse -> Err(Busy), Failed(k) -> Err(LoadFailed(k)). Waiter that sees Ready after waiting
//!     /// takes it. Marks last_used.
//!     pub(crate) fn acquire(self: &Arc<Self>, wait: AcquireWait<'_>) -> Result<Lease<M>, AcquireError>;
//!     /// Import path. Err(Refused<M>) when InUse or shut down (Refused derefs to the model; caller keeps it). Otherwise replaces any Ready model,
//!     /// bumps epoch (an in-flight load becomes stale), state Ready, last_used = now, wakes waiters.
//!     /// Ok(retired) = the previously Ready model, if any.
//!     pub(crate) fn install(&self, model: M) -> Result<Retired<M>, Refused<M>>;
//!     /// Ready -> NotLoaded and returns the model iff now - last_used >= idle_after (exactly at
//!     /// the threshold unloads). Never touches InUse/Loading/Failed/NotLoaded/shut down.
//!     pub(crate) fn unload_if_idle(&self, idle_after: Duration) -> Option<Retired<M>>;
//!     /// Scheduler hint, no polling: Some(remaining) only while Ready (saturating at ZERO),
//!     /// None otherwise (incl. after shutdown) so the idle task can park/exit.
//!     pub(crate) fn idle_remaining(&self, idle_after: Duration) -> Option<Duration>;
//!     /// Drop-the-model-and-reset (import replacing, file replaced): bumps epoch, state -> NotLoaded.
//!     /// Ready model is returned; InUse model is discarded by the lease when it is released;
//!     /// Loading result becomes stale. Waiters wake with Err(NotLoaded).
//!     pub(crate) fn invalidate(&self) -> Retired<M>;
//!     /// Terminal. Returns immediately even while InUse (the lease discards on release).
//!     /// Wakes waiters with Err(Shutdown). begin_load -> ShuttingDown afterwards.
//!     pub(crate) fn shutdown(&self) -> Retired<M>;
//!     /// Status string for Settings. `installed` = model layout validated on disk (no load).
//!     /// NotLoaded: installed ? "unloaded" : "missing"; Loading: "loading"; Ready|InUse: "ready";
//!     /// Failed(Missing): "missing"; Failed(Failed): "error".
//!     pub(crate) fn status(&self, installed: bool) -> &'static str;
//!     /// Also provided (see the pool module): `SystemClock::new()`, `reset_unready()` (Loading|Failed ->
//!     /// NotLoaded + epoch bump, Ready/InUse untouched; import admission) and the idle task body
//!     /// `idle_step(idle_after) -> IdleStep<M>` = `Unloaded(Retired<M>)` | `Exit`: parks on the pool
//!     /// condvar while not Ready, sleeps until idle, returns Exit at shutdown.
//! }
//! pub(crate) struct Lease<M> { /* Arc<ModelPool>, Option<M>, epoch */ }
//! impl<M> Deref/DerefMut<Target = M> for Lease<M>
//! impl<M> Lease<M> { pub(crate) fn release(self) }  // same as drop
//! impl<M> Drop for Lease<M> // InUse -> Ready, last_used = now, notifies; if epoch moved (invalidate/
//!                           // install/shutdown) the model is dropped AFTER the lock is released.
//! ```
//!
//! Runtime acceptance expectations that unit tests here cannot reach (ParakeetTDT, AppHandle):
//! - main.rs no longer calls `speech_runtime::spawn_warm_model_async` (reviewer: grep the symbol is gone).
//! - Start path calls `begin_load` (spawning exactly one loader thread on Start) and never blocks on it;
//!   `run_streaming_worker` takes the pool/loader handle, acquires with
//!   `deadline = input_close + FINALIZATION_TIMEOUT (45 s)` and `cancelled = intake closed by Cancel|Shutdown`,
//!   BEFORE draining the bounded queue; segments stay queued in the existing BoundedIntake meanwhile.
//! - Missing/invalid layout -> `FailureKind::Missing`; other load errors -> `Failed`; both map to the existing
//!   safe codes (no raw detail). A failed state is retried by the next begin_load.
//! - `get_speech_model_status` uses `status(installed)` where `installed` = layout validation only.
//! - Idle task: sleeps `idle_remaining`, calls `unload_if_idle(MODEL_IDLE_UNLOAD = 300 s)`, drops the
//!   returned Retired outside every lock, exits when `idle_remaining` is None at shutdown; shutdown path
//!   hands the Retired to a detached thread so `stop_and_drain_speech` never waits on ONNX teardown.

#[path = "../src/speech_model_pool.rs"]
#[allow(dead_code)]
mod speech_model_pool;

use speech_model_pool::{
    AcquireError, AcquireWait, FailureKind, FinishOutcome, IdleStep, LoadDecision, ModelPool,
    PoolClock, PoolState, SystemClock,
};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(300);

struct ManualClock(AtomicU64);
impl ManualClock {
    fn new() -> Arc<Self> {
        Arc::new(Self(AtomicU64::new(1_000_000_000)))
    }
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
    }
}
impl PoolClock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct DropEvent {
    id: u32,
    pool_unlocked: bool,
}

struct Log {
    pool: OnceLock<Weak<ModelPool<Probe>>>,
    events: Mutex<Vec<DropEvent>>,
    drop_delay: Duration,
}
impl Log {
    fn new() -> Arc<Self> {
        Self::slow(Duration::ZERO)
    }
    fn slow(drop_delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            pool: OnceLock::new(),
            events: Mutex::new(Vec::new()),
            drop_delay,
        })
    }
    fn events(&self) -> Vec<DropEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

/// Stand-in for ParakeetTDT. On drop it proves the pool lock is free by querying
/// `state()` from another thread; if drop ran under the pool lock the query times out.
struct Probe {
    id: u32,
    log: Arc<Log>,
}
impl Drop for Probe {
    fn drop(&mut self) {
        let unlocked = match self.log.pool.get().and_then(Weak::upgrade) {
            None => true,
            Some(pool) => {
                let (tx, rx) = mpsc::channel();
                thread::spawn(move || {
                    let _ = pool.state();
                    let _ = tx.send(());
                });
                rx.recv_timeout(Duration::from_millis(400)).is_ok()
            }
        };
        if !self.log.drop_delay.is_zero() {
            thread::sleep(self.log.drop_delay);
        }
        self.log.events.lock().unwrap().push(DropEvent {
            id: self.id,
            pool_unlocked: unlocked,
        });
    }
}

fn pool_with(log: &Arc<Log>) -> (Arc<ModelPool<Probe>>, Arc<ManualClock>) {
    let clock = ManualClock::new();
    let pool = ModelPool::new(clock.clone());
    log.pool.set(Arc::downgrade(&pool)).ok();
    (pool, clock)
}

fn probe(log: &Arc<Log>, id: u32) -> Probe {
    Probe {
        id,
        log: log.clone(),
    }
}

fn never() -> &'static (dyn Fn() -> bool + Sync) {
    &|| false
}

fn wait_for(deadline_ms: u64) -> AcquireWait<'static> {
    AcquireWait {
        deadline: Some(Instant::now() + Duration::from_millis(deadline_ms)),
        cancelled: never(),
    }
}

fn start(pool: &ModelPool<Probe>) -> speech_model_pool::LoadTicket {
    match pool.begin_load() {
        LoadDecision::Start(ticket) => ticket,
        _ => panic!("expected Start"),
    }
}

fn install_ready(pool: &Arc<ModelPool<Probe>>, log: &Arc<Log>, id: u32) {
    let ticket = start(pool);
    assert!(matches!(
        pool.finish_load(ticket, Ok(probe(log, id))),
        FinishOutcome::Installed
    ));
}

// ---------- no load at startup / single flight ----------

#[test]
fn new_pool_is_not_loaded_and_does_nothing_until_first_use() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert_eq!(pool.idle_remaining(IDLE), None);
    assert!(pool.unload_if_idle(Duration::ZERO).is_none());
    assert_eq!(pool.status(true), "unloaded");
    assert_eq!(pool.status(false), "missing");
    assert!(matches!(
        pool.acquire(wait_for(20)),
        Err(AcquireError::NotLoaded)
    ));
}

#[test]
fn concurrent_first_uses_trigger_exactly_one_load() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let barrier = Arc::new(Barrier::new(16));
    let starts = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..16)
        .map(|_| {
            let (pool, barrier, starts) = (pool.clone(), barrier.clone(), starts.clone());
            thread::spawn(move || {
                barrier.wait();
                match pool.begin_load() {
                    LoadDecision::Start(ticket) => {
                        starts.fetch_add(1, Ordering::SeqCst);
                        Some(ticket)
                    }
                    LoadDecision::AlreadyLoading => None,
                    _ => panic!("unexpected decision"),
                }
            })
        })
        .collect();
    let tickets: Vec<_> = handles
        .into_iter()
        .filter_map(|h| h.join().unwrap())
        .collect();
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(pool.state(), PoolState::Loading);
    let ticket = tickets.into_iter().next().unwrap();
    pool.finish_load(ticket, Ok(probe(&log, 1)));
    assert!(matches!(pool.begin_load(), LoadDecision::AlreadyLoaded));
    assert_eq!(pool.state(), PoolState::Ready);
}

// ---------- capture before model ready, nothing lost ----------

#[test]
fn worker_acquire_blocks_while_loading_then_drains_every_queued_segment_in_order() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    // Same bounded queue shape as BoundedIntake (SEGMENT_QUEUE_CAPACITY = 32).
    let (tx, rx) = mpsc::sync_channel::<u32>(32);
    let acquired = Arc::new(AtomicBool::new(false));
    let worker = {
        let (pool, acquired) = (pool.clone(), acquired.clone());
        thread::spawn(move || {
            let lease = pool.acquire(wait_for(5_000)).expect("lease after load");
            acquired.store(true, Ordering::SeqCst);
            let model_id = lease.deref().id;
            let mut seen = Vec::new();
            while let Ok(segment) = rx.recv_timeout(Duration::from_millis(100)) {
                seen.push(segment);
            }
            (model_id, seen)
        })
    };
    for segment in 0..24u32 {
        tx.try_send(segment)
            .expect("capture keeps queueing while model loads");
    }
    thread::sleep(Duration::from_millis(60));
    assert!(
        !acquired.load(Ordering::SeqCst),
        "worker must wait, not fail, while Loading"
    );
    pool.finish_load(ticket, Ok(probe(&log, 7)));
    drop(tx);
    let (model_id, seen) = worker.join().unwrap();
    assert_eq!(model_id, 7);
    assert_eq!(seen, (0..24).collect::<Vec<_>>());
    assert_eq!(
        pool.state(),
        PoolState::Ready,
        "lease drop returns model to Ready"
    );
}

// ---------- deadline / cancel / shutdown while waiting ----------

#[test]
fn acquire_times_out_at_deadline_while_loading_and_load_may_still_finish() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    let began = Instant::now();
    let result = pool.acquire(wait_for(80));
    assert!(matches!(result, Err(AcquireError::Timeout)));
    assert!(
        began.elapsed() >= Duration::from_millis(70) && began.elapsed() < Duration::from_secs(2)
    );
    assert_eq!(pool.state(), PoolState::Loading);
    pool.finish_load(ticket, Ok(probe(&log, 1)));
    assert_eq!(
        pool.state(),
        PoolState::Ready,
        "late load result is kept for the next use"
    );
}

#[test]
fn acquire_without_deadline_is_cancelled_promptly_by_predicate() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let _ticket = start(&pool);
    let cancel = Arc::new(AtomicBool::new(false));
    let waiter = {
        let (pool, cancel) = (pool.clone(), cancel.clone());
        thread::spawn(move || {
            let check = move || cancel.load(Ordering::SeqCst);
            let began = Instant::now();
            let result = pool
                .acquire(AcquireWait {
                    deadline: None,
                    cancelled: &check,
                })
                .map(|_| ());
            (result, began.elapsed())
        })
    };
    thread::sleep(Duration::from_millis(40));
    cancel.store(true, Ordering::SeqCst);
    let (result, took) = waiter.join().unwrap();
    assert_eq!(result.unwrap_err(), AcquireError::Cancelled);
    assert!(took < Duration::from_secs(2));
}

#[test]
fn shutdown_wakes_waiters_returns_immediately_and_blocks_new_loads() {
    let log = Log::slow(Duration::from_millis(500));
    let (pool, _) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let lease = pool.acquire(wait_for(100)).unwrap();
    // A second waiter on a Loading pool must see Shutdown.
    let log2 = Log::new();
    let (loading, _) = pool_with(&log2);
    let _t = start(&loading);
    let waiter = {
        let loading = loading.clone();
        thread::spawn(move || loading.acquire(wait_for(5_000)).map(|_| ()).unwrap_err())
    };
    thread::sleep(Duration::from_millis(30));
    let began = Instant::now();
    let retired = loading.shutdown();
    assert!(retired.is_empty());
    assert_eq!(waiter.join().unwrap(), AcquireError::Shutdown);
    assert!(matches!(loading.begin_load(), LoadDecision::ShuttingDown));

    // Shutdown while InUse returns at once (the 500 ms probe drop must not be waited on).
    let in_use_began = Instant::now();
    let retired = pool.shutdown();
    assert!(
        retired.is_empty(),
        "model is checked out; lease discards it later"
    );
    assert!(in_use_began.elapsed() < Duration::from_millis(300));
    assert!(began.elapsed() < Duration::from_secs(2));
    drop(lease);
    let events = log.events();
    assert_eq!(
        events,
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
    assert_eq!(pool.idle_remaining(IDLE), None);
}

// ---------- failure and missing ----------

#[test]
fn load_failure_reports_kind_to_waiters_and_is_retryable() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    let waiter = {
        let pool = pool.clone();
        thread::spawn(move || pool.acquire(wait_for(5_000)).map(|_| ()).unwrap_err())
    };
    thread::sleep(Duration::from_millis(30));
    pool.finish_load(ticket, Err(FailureKind::Failed));
    assert_eq!(
        waiter.join().unwrap(),
        AcquireError::LoadFailed(FailureKind::Failed)
    );
    assert_eq!(pool.state(), PoolState::Failed(FailureKind::Failed));
    assert_eq!(pool.status(true), "error");

    // Retry on next use (file may have been replaced).
    let retry = start(&pool);
    assert_eq!(pool.state(), PoolState::Loading);
    pool.finish_load(retry, Ok(probe(&log, 2)));
    assert_eq!(pool.state(), PoolState::Ready);
    assert_eq!(pool.status(true), "ready");
}

#[test]
fn missing_model_maps_to_missing_status_and_acquire_error() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    pool.finish_load(ticket, Err(FailureKind::Missing));
    assert_eq!(
        pool.status(true),
        "missing",
        "load discovered files are gone"
    );
    assert!(matches!(
        pool.acquire(wait_for(20)),
        Err(AcquireError::LoadFailed(FailureKind::Missing))
    ));
    assert!(
        matches!(pool.begin_load(), LoadDecision::Start(_)),
        "retry allowed after missing"
    );
}

#[test]
fn status_strings_cover_every_state() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    assert_eq!(pool.status(true), "unloaded");
    assert_eq!(pool.status(false), "missing");
    let ticket = start(&pool);
    assert_eq!(pool.status(true), "loading");
    pool.finish_load(ticket, Ok(probe(&log, 1)));
    assert_eq!(pool.status(true), "ready");
    let lease = pool.acquire(wait_for(50)).unwrap();
    assert_eq!(pool.state(), PoolState::InUse);
    assert_eq!(pool.status(true), "ready");
    drop(lease);
    drop(pool.unload_if_idle(Duration::ZERO));
    assert_eq!(pool.status(true), "unloaded");
}

// ---------- import (epoch) ----------

#[test]
fn import_during_load_makes_the_load_result_stale_and_keeps_the_imported_model() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    let epoch_before = pool.epoch();
    let waiter = {
        let pool = pool.clone();
        thread::spawn(move || pool.acquire(wait_for(5_000)).map(|lease| lease.deref().id))
    };
    thread::sleep(Duration::from_millis(30));
    assert!(pool.install(probe(&log, 100)).unwrap().is_empty());
    assert!(pool.epoch() > epoch_before);
    assert_eq!(
        waiter.join().unwrap().unwrap(),
        100,
        "waiter takes the imported model"
    );
    match pool.finish_load(ticket, Ok(probe(&log, 1))) {
        FinishOutcome::Stale(retired) => assert!(!retired.is_empty()),
        FinishOutcome::Installed => panic!("stale load must not replace the imported model"),
    }
    assert_eq!(pool.state(), PoolState::Ready);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
    assert_eq!(pool.acquire(wait_for(50)).unwrap().id, 100);
}

#[test]
fn import_is_refused_while_in_use_and_hands_the_model_back() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let lease = pool.acquire(wait_for(50)).unwrap();
    let returned = pool
        .install(probe(&log, 2))
        .err()
        .expect("refused while InUse");
    assert_eq!(returned.id, 2);
    drop(returned);
    drop(lease);
    assert_eq!(pool.state(), PoolState::Ready);
}

#[test]
fn import_replaces_ready_model_and_returns_old_one_for_dropping_outside_lock() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let retired = pool.install(probe(&log, 2)).unwrap();
    assert!(!retired.is_empty());
    assert!(
        log.events().is_empty(),
        "pool must not drop the replaced model itself"
    );
    drop(retired);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
}

#[test]
fn import_then_idle_policy_unloads_the_imported_model() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    assert!(pool.install(probe(&log, 5)).unwrap().is_empty());
    assert_eq!(pool.idle_remaining(IDLE), Some(IDLE));
    clock.advance(IDLE);
    let retired = pool
        .unload_if_idle(IDLE)
        .expect("imported model follows idle policy");
    drop(retired);
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert_eq!(pool.status(true), "unloaded");
}

#[test]
fn invalidate_resets_ready_loading_and_in_use_without_leaking_results() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    // Ready
    install_ready(&pool, &log, 1);
    let retired = pool.invalidate();
    assert!(!retired.is_empty());
    drop(retired);
    assert_eq!(pool.state(), PoolState::NotLoaded);
    // Loading -> stale
    let ticket = start(&pool);
    assert!(pool.invalidate().is_empty());
    assert!(matches!(
        pool.finish_load(ticket, Ok(probe(&log, 2))),
        FinishOutcome::Stale(_)
    ));
    assert_eq!(pool.state(), PoolState::NotLoaded);
    // InUse -> discarded on release
    install_ready(&pool, &log, 3);
    let lease = pool.acquire(wait_for(50)).unwrap();
    assert!(pool.invalidate().is_empty());
    drop(lease);
    assert_eq!(pool.state(), PoolState::NotLoaded);
    let ids: Vec<_> = log
        .events()
        .into_iter()
        .map(|e| (e.id, e.pool_unlocked))
        .collect();
    assert_eq!(ids, vec![(1, true), (2, true), (3, true)]);
}

// ---------- idle unload ----------

#[test]
fn idle_unload_happens_exactly_at_threshold() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    clock.advance(IDLE - Duration::from_nanos(1));
    assert!(pool.unload_if_idle(IDLE).is_none());
    assert_eq!(pool.idle_remaining(IDLE), Some(Duration::from_nanos(1)));
    clock.advance(Duration::from_nanos(1));
    assert_eq!(pool.idle_remaining(IDLE), Some(Duration::ZERO));
    let retired = pool.unload_if_idle(IDLE).expect("unload at threshold");
    assert!(!retired.is_empty());
    assert_eq!(pool.state(), PoolState::NotLoaded);
    drop(retired);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
    assert_eq!(pool.idle_remaining(IDLE), None);
    assert!(
        pool.unload_if_idle(IDLE).is_none(),
        "second call is a no-op"
    );
}

#[test]
fn use_cancels_a_pending_unload_and_restarts_the_idle_clock() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    clock.advance(Duration::from_secs(299));
    drop(pool.acquire(wait_for(50)).unwrap()); // use at t=299s
    clock.advance(Duration::from_secs(1)); // t=300s since load, only 1 s since use
    assert!(pool.unload_if_idle(IDLE).is_none());
    assert_eq!(pool.idle_remaining(IDLE), Some(Duration::from_secs(299)));
    clock.advance(Duration::from_secs(299));
    assert!(pool.unload_if_idle(IDLE).is_some());
}

#[test]
fn lease_hold_time_counts_as_use_not_idle() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let lease = pool.acquire(wait_for(50)).unwrap();
    clock.advance(Duration::from_secs(900)); // long dictation
    assert!(pool.unload_if_idle(IDLE).is_none(), "never unload InUse");
    assert_eq!(pool.idle_remaining(IDLE), None, "InUse parks the idle task");
    drop(lease);
    assert!(
        pool.unload_if_idle(IDLE).is_none(),
        "idle clock restarts at release"
    );
    clock.advance(IDLE);
    assert!(pool.unload_if_idle(IDLE).is_some());
}

#[test]
fn idle_never_touches_loading_failed_or_shut_down_pools() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    let ticket = start(&pool);
    clock.advance(IDLE * 3);
    assert!(pool.unload_if_idle(Duration::ZERO).is_none());
    assert_eq!(pool.idle_remaining(IDLE), None);
    pool.finish_load(ticket, Err(FailureKind::Failed));
    assert!(pool.unload_if_idle(Duration::ZERO).is_none());
    assert_eq!(pool.state(), PoolState::Failed(FailureKind::Failed));
    install_ready(&pool, &log, 1);
    drop(pool.shutdown());
    clock.advance(IDLE);
    assert!(pool.unload_if_idle(IDLE).is_none());
    assert_eq!(pool.idle_remaining(IDLE), None);
}

#[test]
fn concurrent_use_and_unload_never_drop_a_leased_model() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let stop = Arc::new(AtomicBool::new(false));
    let unloader = {
        let (pool, stop, clock) = (pool.clone(), stop.clone(), clock.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                clock.advance(IDLE);
                drop(pool.unload_if_idle(IDLE));
            }
        })
    };
    for round in 0..200u32 {
        let ticket = match pool.begin_load() {
            LoadDecision::Start(ticket) => Some(ticket),
            _ => None,
        };
        if let Some(ticket) = ticket {
            pool.finish_load(ticket, Ok(probe(&log, 1_000 + round)));
        }
        if let Ok(lease) = pool.acquire(wait_for(500)) {
            assert_eq!(pool.state(), PoolState::InUse);
            let _ = lease.deref().id;
        }
    }
    stop.store(true, Ordering::SeqCst);
    unloader.join().unwrap();
    assert!(log.events().iter().all(|e| e.pool_unlocked));
}

// ---------- drop outside locks ----------

#[test]
fn lease_dropped_after_epoch_move_drops_model_outside_the_lock() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    install_ready(&pool, &log, 9);
    let lease = pool.acquire(wait_for(50)).unwrap();
    drop(pool.shutdown());
    drop(lease);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 9,
            pool_unlocked: true
        }]
    );
}

#[test]
fn slow_model_teardown_does_not_hold_the_pool_lock() {
    let log = Log::slow(Duration::from_millis(300));
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    clock.advance(IDLE);
    let retired = pool.unload_if_idle(IDLE).unwrap();
    let dropper = thread::spawn(move || drop(retired));
    let began = Instant::now();
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert!(matches!(pool.begin_load(), LoadDecision::Start(_)));
    assert!(
        began.elapsed() < Duration::from_millis(200),
        "state queries must not wait on teardown"
    );
    dropper.join().unwrap();
}

// ---------- worker retrigger loop (NotLoaded between press and acquire) ----------

/// Mirrors `acquire_model_buffering`: NotLoaded -> trigger a load -> acquire again.
/// `load` decides each load's result. Bounded so an unbounded retrigger fails the test.
fn worker_acquire(
    pool: &Arc<ModelPool<Probe>>,
    loads: &AtomicUsize,
    load: &dyn Fn() -> Result<Probe, FailureKind>,
) -> Result<u32, AcquireError> {
    for _ in 0..8 {
        match pool.acquire(wait_for(500)) {
            Ok(lease) => return Ok(lease.id),
            Err(AcquireError::NotLoaded) => {
                if let LoadDecision::Start(ticket) = pool.begin_load() {
                    loads.fetch_add(1, Ordering::SeqCst);
                    pool.finish_load(ticket, load());
                }
            }
            Err(other) => return Err(other),
        }
    }
    panic!("worker retriggered the load without bound");
}

#[test]
fn idle_unload_between_press_and_acquire_retriggers_exactly_one_load() {
    let log = Log::new();
    let (pool, clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    clock.advance(IDLE);
    drop(pool.unload_if_idle(IDLE)); // unloaded after the press, before the worker acquires
    let loads = AtomicUsize::new(0);
    let id = worker_acquire(&pool, &loads, &|| Ok(probe(&log, 2))).unwrap();
    assert_eq!(id, 2);
    assert_eq!(loads.load(Ordering::SeqCst), 1);
}

#[test]
fn persistent_load_failure_ends_the_retrigger_loop_after_one_load() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let loads = AtomicUsize::new(0);
    let result = worker_acquire(&pool, &loads, &|| Err(FailureKind::Failed));
    assert_eq!(
        result.unwrap_err(),
        AcquireError::LoadFailed(FailureKind::Failed)
    );
    assert_eq!(
        loads.load(Ordering::SeqCst),
        1,
        "Failed is sticky until the next press"
    );
    // The next press (ensure_model_load) restarts the load; the worker then acquires it.
    let LoadDecision::Start(ticket) = pool.begin_load() else {
        panic!("a failed load is retried by the next press");
    };
    loads.fetch_add(1, Ordering::SeqCst);
    pool.finish_load(ticket, Ok(probe(&log, 3)));
    let id = worker_acquire(&pool, &loads, &|| panic!("no further load needed")).unwrap();
    assert_eq!(id, 3);
    assert_eq!(loads.load(Ordering::SeqCst), 2);
}

#[test]
fn load_failure_while_waiting_wakes_the_recording_worker_with_the_failure_kind() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    let worker = {
        let pool = pool.clone();
        thread::spawn(move || pool.acquire(wait_for(5_000)).map(|_| ()).unwrap_err())
    };
    thread::sleep(Duration::from_millis(30));
    pool.finish_load(ticket, Err(FailureKind::Missing));
    assert_eq!(
        worker.join().unwrap(),
        AcquireError::LoadFailed(FailureKind::Missing)
    );
    // Next press works: begin_load starts a fresh load and a following acquire succeeds.
    let retry = start(&pool);
    pool.finish_load(retry, Ok(probe(&log, 4)));
    assert_eq!(pool.acquire(wait_for(50)).unwrap().id, 4);
}

// ---------- idle task body racing other transitions ----------

#[test]
fn idle_step_parks_until_a_model_exists_then_unloads_after_the_idle_period() {
    let log = Log::new();
    let pool = ModelPool::new(Arc::new(SystemClock::new()));
    log.pool.set(Arc::downgrade(&pool)).ok();
    let task = {
        let pool = pool.clone();
        thread::spawn(move || pool.idle_step(Duration::from_millis(80)))
    };
    thread::sleep(Duration::from_millis(40));
    assert!(!task.is_finished(), "parks while nothing is loaded");
    drop(pool.install(probe(&log, 1)).unwrap());
    let began = Instant::now();
    match task.join().unwrap() {
        IdleStep::Unloaded(retired) => {
            assert!(!retired.is_empty());
            assert!(
                began.elapsed() >= Duration::from_millis(60),
                "not before the idle period"
            );
            drop(retired);
        }
        IdleStep::Exit => panic!("expected unload"),
    }
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
}

#[test]
fn use_during_the_idle_sleep_postpones_the_unload() {
    let log = Log::new();
    let pool = ModelPool::new(Arc::new(SystemClock::new()));
    log.pool.set(Arc::downgrade(&pool)).ok();
    drop(pool.install(probe(&log, 1)).unwrap());
    let task = {
        let pool = pool.clone();
        thread::spawn(move || pool.idle_step(Duration::from_millis(150)))
    };
    thread::sleep(Duration::from_millis(60));
    let lease = pool.acquire(wait_for(100)).unwrap();
    thread::sleep(Duration::from_millis(200)); // longer than the idle period, but InUse
    assert!(!task.is_finished(), "never unload InUse");
    let released = Instant::now();
    drop(lease);
    match task.join().unwrap() {
        IdleStep::Unloaded(retired) => {
            assert!(
                released.elapsed() >= Duration::from_millis(120),
                "idle clock restarts at release"
            );
            drop(retired);
        }
        IdleStep::Exit => panic!("expected unload"),
    }
}

#[test]
fn shutdown_during_the_idle_sleep_exits_the_task_and_leaves_the_model_to_shutdown() {
    let log = Log::new();
    let pool = ModelPool::new(Arc::new(SystemClock::new()));
    log.pool.set(Arc::downgrade(&pool)).ok();
    drop(pool.install(probe(&log, 1)).unwrap());
    let task = {
        let pool = pool.clone();
        thread::spawn(move || pool.idle_step(Duration::from_secs(3600)))
    };
    thread::sleep(Duration::from_millis(30));
    let retired = pool.shutdown();
    assert!(
        !retired.is_empty(),
        "shutdown, not the idle task, retires the model"
    );
    assert!(matches!(task.join().unwrap(), IdleStep::Exit));
    drop(retired);
    assert_eq!(
        log.events(),
        vec![DropEvent {
            id: 1,
            pool_unlocked: true
        }]
    );
}

#[test]
fn install_during_the_idle_sleep_resets_the_clock_for_the_new_model() {
    let log = Log::new();
    let pool = ModelPool::new(Arc::new(SystemClock::new()));
    log.pool.set(Arc::downgrade(&pool)).ok();
    drop(pool.install(probe(&log, 1)).unwrap());
    let task = {
        let pool = pool.clone();
        thread::spawn(move || pool.idle_step(Duration::from_millis(150)))
    };
    thread::sleep(Duration::from_millis(100));
    let installed = Instant::now();
    drop(pool.install(probe(&log, 2)).unwrap()); // import replaces the model mid-sleep
    match task.join().unwrap() {
        IdleStep::Unloaded(retired) => {
            assert!(
                installed.elapsed() >= Duration::from_millis(120),
                "new model gets a full idle period"
            );
            drop(retired);
        }
        IdleStep::Exit => panic!("expected unload"),
    }
    let ids: Vec<_> = log
        .events()
        .into_iter()
        .map(|e| (e.id, e.pool_unlocked))
        .collect();
    assert_eq!(ids, vec![(1, true), (2, true)]);
}

#[test]
fn reset_unready_clears_loading_and_failed_but_never_a_ready_or_leased_model() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    pool.reset_unready();
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert!(matches!(
        pool.finish_load(ticket, Ok(probe(&log, 1))),
        FinishOutcome::Stale(_)
    ));
    let failed = start(&pool);
    pool.finish_load(failed, Err(FailureKind::Failed));
    pool.reset_unready();
    assert_eq!(pool.state(), PoolState::NotLoaded);
    install_ready(&pool, &log, 2);
    pool.reset_unready();
    assert_eq!(pool.state(), PoolState::Ready);
    let lease = pool.acquire(wait_for(50)).unwrap();
    pool.reset_unready();
    assert_eq!(pool.state(), PoolState::InUse);
    drop(lease);
}

// ---------- unload right after a dictation session (unload_now) ----------
//
// Contract for the new primitive (name chosen by the tests; fixer must provide exactly this):
//   pub(crate) fn unload_now(&self) -> Option<Retired<M>>;
// Ready + no lease out + not shut down -> slot becomes NotLoaded, returns the model (no idle
// threshold, no epoch requirement), wakes waiters. Every other state -> None, state unchanged.

#[test]
fn unload_now_takes_an_unleased_ready_model_at_once_and_the_next_acquire_reloads() {
    let log = Log::new();
    let (pool, _clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    // No clock advance: last_used == now, so only an idle-gated unload would refuse.
    assert!(
        pool.unload_if_idle(IDLE).is_none(),
        "control: idle gate still holds"
    );
    let retired = pool
        .unload_now()
        .expect("ready and unleased unloads immediately");
    assert!(!retired.is_empty());
    assert_eq!(pool.state(), PoolState::NotLoaded);
    assert_eq!(
        pool.status(true),
        "unloaded",
        "Settings shows unloaded, not missing"
    );
    assert!(
        matches!(pool.acquire(wait_for(20)), Err(AcquireError::NotLoaded)),
        "reload path engages"
    );
    assert!(
        log.events().is_empty(),
        "the pool never drops the model itself"
    );
    drop(retired);
    assert_eq!(
        log.events()
            .into_iter()
            .map(|e| (e.id, e.pool_unlocked))
            .collect::<Vec<_>>(),
        vec![(1, true)],
        "dropped by the caller with the pool lock free"
    );
    // The cycle is repeatable: reload, lease, release, unload again.
    install_ready(&pool, &log, 2);
    let lease = pool.acquire(wait_for(50)).unwrap();
    lease.release();
    assert!(pool.unload_now().is_some());
    assert_eq!(pool.state(), PoolState::NotLoaded);
}

#[test]
fn unload_now_refuses_while_leased_and_the_lease_still_returns_the_model_to_ready() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let lease = pool.acquire(wait_for(50)).unwrap();
    assert!(
        pool.unload_now().is_none(),
        "a newer session's lease is never robbed"
    );
    assert_eq!(pool.state(), PoolState::InUse);
    assert_eq!(lease.deref().id, 1, "lease still owns a live model");
    drop(lease);
    assert_eq!(pool.state(), PoolState::Ready);
    assert!(log.events().is_empty(), "nothing was dropped");
    assert!(pool.unload_now().is_some(), "once released it can unload");
}

#[test]
fn unload_now_never_touches_an_in_flight_load_and_the_load_still_installs() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    let ticket = start(&pool);
    assert!(pool.unload_now().is_none());
    assert_eq!(pool.state(), PoolState::Loading);
    assert!(
        matches!(
            pool.finish_load(ticket, Ok(probe(&log, 3))),
            FinishOutcome::Installed
        ),
        "ticket epoch must not have been invalidated by unload_now"
    );
    assert_eq!(pool.state(), PoolState::Ready);
    assert!(matches!(pool.begin_load(), LoadDecision::AlreadyLoaded));
}

#[test]
fn unload_now_is_a_no_op_for_not_loaded_failed_and_shutdown() {
    let log = Log::new();
    let (pool, _) = pool_with(&log);
    assert!(pool.unload_now().is_none());
    assert_eq!(pool.state(), PoolState::NotLoaded);

    for kind in [FailureKind::Failed, FailureKind::Missing] {
        let ticket = start(&pool);
        pool.finish_load(ticket, Err(kind));
        assert!(pool.unload_now().is_none());
        assert_eq!(
            pool.state(),
            PoolState::Failed(kind),
            "failure is not cleared by unload_now"
        );
        pool.reset_unready();
    }

    install_ready(&pool, &log, 4);
    let retired = pool.shutdown();
    assert!(!retired.is_empty());
    let epoch = pool.epoch();
    assert!(
        pool.unload_now().is_none(),
        "after shutdown there is nothing to unload"
    );
    assert_eq!(pool.epoch(), epoch, "no state change");
    drop(retired);
    assert!(matches!(pool.begin_load(), LoadDecision::ShuttingDown));
}

#[test]
fn unload_now_does_not_make_a_parked_idle_task_unload_a_later_model_early() {
    let log = Log::new();
    let (pool, _clock) = pool_with(&log);
    install_ready(&pool, &log, 1);
    let idle = {
        let pool = pool.clone();
        thread::spawn(move || matches!(pool.idle_step(IDLE), IdleStep::Exit))
    };
    thread::sleep(Duration::from_millis(40));
    drop(
        pool.unload_now()
            .expect("unloads while the idle task is sleeping"),
    );
    thread::sleep(Duration::from_millis(40));
    assert!(
        !idle.is_finished(),
        "idle task re-parks on NotLoaded instead of returning"
    );
    install_ready(&pool, &log, 2);
    thread::sleep(Duration::from_millis(40));
    assert_eq!(
        pool.state(),
        PoolState::Ready,
        "a fresh model is not unloaded by a stale timer"
    );
    drop(pool.shutdown());
    assert!(idle.join().unwrap(), "idle task exits on shutdown");
}
