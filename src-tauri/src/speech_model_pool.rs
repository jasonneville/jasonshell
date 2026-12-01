//! Lazy, lease-based pool for the single speech model.
//!
//! Generic over the model type and free of tauri or crate dependencies so the load, idle and
//! lease state machine is testable without ONNX (see `tests/speech_model_pool.rs`).
//!
//! One mutex plus one condvar guard every transition. The pool never drops a model while its
//! lock is held: removed models travel in [`Retired`] (or are dropped by a [`Lease`] after the
//! lock is released), so slow ONNX teardown cannot stall state queries or waiters.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Longest single condvar wait while a load is awaited, so cancellation and deadlines are
/// observed promptly without busy polling.
const WAIT_SLICE: Duration = Duration::from_millis(10);

/// Monotonic time source, injectable so idle policy is testable without sleeping.
pub(crate) trait PoolClock: Send + Sync {
    fn now(&self) -> Duration;
}

pub(crate) struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl PoolClock for SystemClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureKind {
    /// Files absent or the on-disk layout is invalid.
    Missing,
    /// Files present but the model could not be built.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoolState {
    NotLoaded,
    Loading,
    Ready,
    InUse,
    Failed(FailureKind),
}

/// Proof that the holder won the single-flight race; carries the epoch it started in.
#[derive(Debug)]
pub(crate) struct LoadTicket {
    epoch: u64,
}

pub(crate) enum LoadDecision {
    Start(LoadTicket),
    AlreadyLoading,
    AlreadyLoaded,
    ShuttingDown,
}

pub(crate) enum FinishOutcome<M> {
    Installed,
    /// The epoch moved while loading; the pool state was left alone.
    Stale(Retired<M>),
}

/// A model removed from the pool. Dropping it drops the model, outside any pool lock.
#[must_use]
pub(crate) struct Retired<M>(Option<M>);

impl<M> Retired<M> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

/// An import candidate the pool refused to take. Hands the model back to the caller.
pub(crate) struct Refused<M>(M);

impl<M> Deref for Refused<M> {
    type Target = M;

    fn deref(&self) -> &M {
        &self.0
    }
}

impl<M> std::fmt::Debug for Refused<M> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Refused(..)")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AcquireError {
    NotLoaded,
    Busy,
    Timeout,
    Cancelled,
    Shutdown,
    LoadFailed(FailureKind),
}

pub(crate) struct AcquireWait<'a> {
    pub deadline: Option<Instant>,
    /// Polled outside the pool lock; must not call back into the pool.
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

pub(crate) enum IdleStep<M> {
    Unloaded(Retired<M>),
    Exit,
}

enum Slot<M> {
    NotLoaded,
    Loading,
    Ready(M),
    InUse,
    Failed(FailureKind),
}

struct Inner<M> {
    slot: Slot<M>,
    epoch: u64,
    last_used: Duration,
    shutdown: bool,
}

pub(crate) struct ModelPool<M> {
    inner: Mutex<Inner<M>>,
    changed: Condvar,
    clock: Arc<dyn PoolClock>,
}

impl<M: Send + 'static> ModelPool<M> {
    pub(crate) fn new(clock: Arc<dyn PoolClock>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                slot: Slot::NotLoaded,
                epoch: 0,
                last_used: Duration::ZERO,
                shutdown: false,
            }),
            changed: Condvar::new(),
            clock,
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner<M>> {
        // Every transition leaves `Inner` consistent before it can unwind, so a poisoned
        // lock is still safe to use.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn state(&self) -> PoolState {
        match self.lock().slot {
            Slot::NotLoaded => PoolState::NotLoaded,
            Slot::Loading => PoolState::Loading,
            Slot::Ready(_) => PoolState::Ready,
            Slot::InUse => PoolState::InUse,
            Slot::Failed(kind) => PoolState::Failed(kind),
        }
    }

    /// Pool-side epoch: bumped by install, invalidate, reset and shutdown.
    #[allow(dead_code)] // contract surface exercised by tests/speech_model_pool.rs
    pub(crate) fn epoch(&self) -> u64 {
        self.lock().epoch
    }

    pub(crate) fn begin_load(&self) -> LoadDecision {
        let mut inner = self.lock();
        if inner.shutdown {
            return LoadDecision::ShuttingDown;
        }
        match inner.slot {
            Slot::NotLoaded | Slot::Failed(_) => {
                inner.slot = Slot::Loading;
                LoadDecision::Start(LoadTicket { epoch: inner.epoch })
            }
            Slot::Loading => LoadDecision::AlreadyLoading,
            Slot::Ready(_) | Slot::InUse => LoadDecision::AlreadyLoaded,
        }
    }

    pub(crate) fn finish_load(
        &self,
        ticket: LoadTicket,
        result: Result<M, FailureKind>,
    ) -> FinishOutcome<M> {
        let mut inner = self.lock();
        if inner.epoch != ticket.epoch || !matches!(inner.slot, Slot::Loading) {
            drop(inner);
            return FinishOutcome::Stale(Retired(result.ok()));
        }
        match result {
            Ok(model) => {
                inner.slot = Slot::Ready(model);
                inner.last_used = self.clock.now();
            }
            Err(kind) => inner.slot = Slot::Failed(kind),
        }
        drop(inner);
        self.changed.notify_all();
        FinishOutcome::Installed
    }

    /// Leases the model, waiting for an in-flight load. See [`AcquireError`] for outcomes.
    pub(crate) fn acquire(
        self: &Arc<Self>,
        wait: AcquireWait<'_>,
    ) -> Result<Lease<M>, AcquireError> {
        loop {
            let cancelled = (wait.cancelled)();
            let mut inner = self.lock();
            if inner.shutdown {
                return Err(AcquireError::Shutdown);
            }
            match std::mem::replace(&mut inner.slot, Slot::InUse) {
                Slot::Ready(model) => {
                    inner.last_used = self.clock.now();
                    return Ok(Lease {
                        pool: Arc::clone(self),
                        model: Some(model),
                        epoch: inner.epoch,
                    });
                }
                Slot::InUse => return Err(AcquireError::Busy),
                Slot::NotLoaded => {
                    inner.slot = Slot::NotLoaded;
                    return Err(AcquireError::NotLoaded);
                }
                Slot::Failed(kind) => {
                    inner.slot = Slot::Failed(kind);
                    return Err(AcquireError::LoadFailed(kind));
                }
                Slot::Loading => inner.slot = Slot::Loading,
            }
            if cancelled {
                return Err(AcquireError::Cancelled);
            }
            let slice = match wait.deadline {
                None => WAIT_SLICE,
                Some(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(AcquireError::Timeout);
                    }
                    remaining.min(WAIT_SLICE)
                }
            };
            drop(
                self.changed
                    .wait_timeout(inner, slice)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
    }

    /// Import path. Refused while the model is leased; otherwise replaces any ready model and
    /// makes an in-flight load stale.
    pub(crate) fn install(&self, model: M) -> Result<Retired<M>, Refused<M>> {
        let mut inner = self.lock();
        if inner.shutdown || matches!(inner.slot, Slot::InUse) {
            drop(inner);
            return Err(Refused(model));
        }
        let previous = std::mem::replace(&mut inner.slot, Slot::Ready(model));
        inner.epoch = inner.epoch.wrapping_add(1);
        inner.last_used = self.clock.now();
        drop(inner);
        self.changed.notify_all();
        Ok(Retired(match previous {
            Slot::Ready(old) => Some(old),
            _ => None,
        }))
    }

    /// Scheduler primitive: the idle task uses [`Self::idle_step`], which composes this check
    /// with the wait atomically.
    #[allow(dead_code)] // contract surface exercised by tests/speech_model_pool.rs
    pub(crate) fn unload_if_idle(&self, idle_after: Duration) -> Option<Retired<M>> {
        let mut inner = self.lock();
        self.take_if_idle(&mut inner, idle_after)
    }

    /// Unloads a ready, unleased model at once (end of a dictation session). Never touches a
    /// leased, loading, failed or shut-down slot and never bumps the epoch, so an in-flight
    /// load ticket still installs. The caller drops the returned model outside the pool lock.
    pub(crate) fn unload_now(&self) -> Option<Retired<M>> {
        let mut inner = self.lock();
        if inner.shutdown || !matches!(inner.slot, Slot::Ready(_)) {
            return None;
        }
        let retired = match std::mem::replace(&mut inner.slot, Slot::NotLoaded) {
            Slot::Ready(model) => Retired(Some(model)),
            other => {
                inner.slot = other;
                return None;
            }
        };
        drop(inner);
        self.changed.notify_all();
        Some(retired)
    }

    fn take_if_idle(&self, inner: &mut Inner<M>, idle_after: Duration) -> Option<Retired<M>> {
        if inner.shutdown || !matches!(inner.slot, Slot::Ready(_)) {
            return None;
        }
        if self.idle_for(inner) < idle_after {
            return None;
        }
        match std::mem::replace(&mut inner.slot, Slot::NotLoaded) {
            Slot::Ready(model) => Some(Retired(Some(model))),
            other => {
                inner.slot = other;
                None
            }
        }
    }

    fn idle_for(&self, inner: &Inner<M>) -> Duration {
        self.clock.now().saturating_sub(inner.last_used)
    }

    /// Time until the ready model becomes idle; `None` unless a model is idle-eligible.
    #[allow(dead_code)] // contract surface exercised by tests/speech_model_pool.rs
    pub(crate) fn idle_remaining(&self, idle_after: Duration) -> Option<Duration> {
        let inner = self.lock();
        self.remaining(&inner, idle_after)
    }

    fn remaining(&self, inner: &Inner<M>, idle_after: Duration) -> Option<Duration> {
        (!inner.shutdown && matches!(inner.slot, Slot::Ready(_)))
            .then(|| idle_after.saturating_sub(self.idle_for(inner)))
    }

    /// Body of the single idle task. Parks on the pool condvar while nothing is loaded, sleeps
    /// until the ready model would become idle, and returns the model to drop once it is.
    /// Every state change notifies the condvar, so a use cancels a pending unload.
    pub(crate) fn idle_step(&self, idle_after: Duration) -> IdleStep<M> {
        let mut inner = self.lock();
        loop {
            if inner.shutdown {
                return IdleStep::Exit;
            }
            inner = match self.remaining(&inner, idle_after) {
                None => self
                    .changed
                    .wait(inner)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(remaining) if remaining.is_zero() => {
                    if let Some(retired) = self.take_if_idle(&mut inner, idle_after) {
                        return IdleStep::Unloaded(retired);
                    }
                    inner
                }
                Some(remaining) => {
                    self.changed
                        .wait_timeout(inner, remaining)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }

    /// Resets `Loading`/`Failed` to `NotLoaded` and invalidates any in-flight load, leaving a
    /// ready or leased model alone. Used when an import starts.
    pub(crate) fn reset_unready(&self) {
        let mut inner = self.lock();
        if matches!(inner.slot, Slot::Loading | Slot::Failed(_)) {
            inner.slot = Slot::NotLoaded;
            inner.epoch = inner.epoch.wrapping_add(1);
            drop(inner);
            self.changed.notify_all();
        }
    }

    /// Drops the model and resets to `NotLoaded`. A leased model is discarded on release and
    /// an in-flight load becomes stale. Waiters wake with `NotLoaded`.
    #[allow(dead_code)] // contract surface exercised by tests/speech_model_pool.rs
    pub(crate) fn invalidate(&self) -> Retired<M> {
        let mut inner = self.lock();
        inner.epoch = inner.epoch.wrapping_add(1);
        let previous = std::mem::replace(&mut inner.slot, Slot::NotLoaded);
        drop(inner);
        self.changed.notify_all();
        Retired(match previous {
            Slot::Ready(model) => Some(model),
            _ => None,
        })
    }

    /// Terminal. Returns at once even while leased; waiters wake with `Shutdown`.
    pub(crate) fn shutdown(&self) -> Retired<M> {
        let mut inner = self.lock();
        inner.shutdown = true;
        inner.epoch = inner.epoch.wrapping_add(1);
        let previous = std::mem::replace(&mut inner.slot, Slot::NotLoaded);
        drop(inner);
        self.changed.notify_all();
        Retired(match previous {
            Slot::Ready(model) => Some(model),
            _ => None,
        })
    }

    /// Settings status string. `installed` is the on-disk layout check, never a load.
    pub(crate) fn status(&self, installed: bool) -> &'static str {
        match self.state() {
            PoolState::NotLoaded if installed => "unloaded",
            PoolState::NotLoaded | PoolState::Failed(FailureKind::Missing) => "missing",
            PoolState::Loading => "loading",
            PoolState::Ready | PoolState::InUse => "ready",
            PoolState::Failed(FailureKind::Failed) => "error",
        }
    }
}

/// Exclusive access to the model. Dropping it returns the model to the pool, or drops it
/// (after the pool lock is released) when the pool moved on while it was leased.
pub(crate) struct Lease<M: Send + 'static> {
    pool: Arc<ModelPool<M>>,
    model: Option<M>,
    epoch: u64,
}

impl<M: Send + 'static> Lease<M> {
    pub(crate) fn release(self) {
        drop(self);
    }
}

impl<M: Send + 'static> Deref for Lease<M> {
    type Target = M;

    fn deref(&self) -> &M {
        self.model
            .as_ref()
            .expect("lease owns the model until drop")
    }
}

impl<M: Send + 'static> DerefMut for Lease<M> {
    fn deref_mut(&mut self) -> &mut M {
        self.model
            .as_mut()
            .expect("lease owns the model until drop")
    }
}

impl<M: Send + 'static> Drop for Lease<M> {
    fn drop(&mut self) {
        let Some(model) = self.model.take() else {
            return;
        };
        let discarded = {
            let mut inner = self.pool.lock();
            if inner.epoch == self.epoch && !inner.shutdown && matches!(inner.slot, Slot::InUse) {
                inner.slot = Slot::Ready(model);
                inner.last_used = self.pool.clock.now();
                None
            } else {
                Some(model)
            }
        };
        self.pool.changed.notify_all();
        drop(discarded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> Arc<ModelPool<u32>> {
        ModelPool::new(Arc::new(SystemClock::new()))
    }

    #[test]
    fn reset_unready_invalidates_loading_and_failed_but_keeps_ready_models() {
        let pool = pool();
        let LoadDecision::Start(ticket) = pool.begin_load() else {
            panic!("first use starts a load");
        };
        pool.reset_unready();
        assert_eq!(pool.state(), PoolState::NotLoaded);
        assert!(matches!(
            pool.finish_load(ticket, Ok(1)),
            FinishOutcome::Stale(_)
        ));
        assert_eq!(pool.state(), PoolState::NotLoaded);

        let LoadDecision::Start(ticket) = pool.begin_load() else {
            panic!("restart after reset");
        };
        pool.finish_load(ticket, Err(FailureKind::Failed));
        pool.reset_unready();
        assert_eq!(pool.state(), PoolState::NotLoaded);

        let LoadDecision::Start(ticket) = pool.begin_load() else {
            panic!("restart after failure");
        };
        pool.finish_load(ticket, Ok(2));
        let epoch = pool.epoch();
        pool.reset_unready();
        assert_eq!(pool.state(), PoolState::Ready);
        assert_eq!(pool.epoch(), epoch);
    }

    #[test]
    fn idle_step_parks_until_a_model_is_ready_then_unloads_it_and_exits_on_shutdown() {
        let pool = pool();
        let idle = {
            let pool = Arc::clone(&pool);
            std::thread::spawn(move || {
                let mut unloaded = 0;
                loop {
                    match pool.idle_step(Duration::from_millis(40)) {
                        IdleStep::Unloaded(retired) => {
                            assert!(!retired.is_empty());
                            unloaded += 1;
                        }
                        IdleStep::Exit => return unloaded,
                    }
                }
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        let LoadDecision::Start(ticket) = pool.begin_load() else {
            panic!("start load");
        };
        pool.finish_load(ticket, Ok(7));
        let began = Instant::now();
        while pool.state() != PoolState::NotLoaded {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "idle task must unload"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(began.elapsed() >= Duration::from_millis(30));
        drop(pool.shutdown());
        assert_eq!(idle.join().expect("idle task exits"), 1);
    }
}
