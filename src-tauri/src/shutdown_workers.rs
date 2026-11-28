//! Owned native work barriers. Closing admission never detaches unfinished work.
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DRAIN_DEADLINE: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Inner {
    closed: bool,
    failed: bool,
    threads: Vec<JoinHandle<()>>,
}

/// Count of unfinished work (running worker threads plus live permits) with a
/// condition variable: `drain` sleeps until the count reaches zero or its deadline
/// passes instead of polling.
#[derive(Default)]
struct Gate {
    unfinished: Mutex<usize>,
    idle: Condvar,
}

impl Gate {
    fn count(&self) -> std::sync::MutexGuard<'_, usize> {
        // The count stays meaningful after a panic elsewhere; never wedge the exit on poison.
        self.unfinished
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(self: &Arc<Self>) -> Unit {
        *self.count() += 1;
        Unit(Arc::clone(self))
    }

    /// Waits until nothing is unfinished. `false` = the deadline passed first.
    fn wait_idle(&self, deadline: Instant) -> bool {
        let mut unfinished = self.count();
        while *unfinished != 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            unfinished = self
                .idle
                .wait_timeout(unfinished, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// One unit of unfinished work; ends (and wakes `drain`) on drop, panics included.
struct Unit(Arc<Gate>);
impl Drop for Unit {
    fn drop(&mut self) {
        let mut unfinished = self.0.count();
        *unfinished = unfinished.saturating_sub(1);
        let idle = *unfinished == 0;
        drop(unfinished);
        if idle {
            self.0.idle.notify_all();
        }
    }
}

#[derive(Default)]
pub(crate) struct WorkerGroup {
    inner: Mutex<Inner>,
    gate: Arc<Gate>,
}
pub(crate) struct WorkPermit(#[allow(dead_code)] Unit);
impl WorkerGroup {
    pub fn enter(&self) -> Result<WorkPermit, String> {
        let inner = self
            .inner
            .lock()
            .map_err(|_| "worker admission unavailable")?;
        if inner.closed {
            return Err("worker admission is closed".into());
        }
        let permit = WorkPermit(self.gate.begin());
        drop(inner);
        Ok(permit)
    }
    pub fn spawn(&self, work: impl FnOnce() + Send + 'static) -> Result<(), String> {
        self.spawn_named("jasonshell-shell-worker", work)
    }
    pub fn spawn_named(
        &self,
        name: &str,
        work: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "worker ownership unavailable")?;
        if inner.closed {
            return Err("worker admission is closed".into());
        }
        // Housekeeping only: join workers that already ended so the handle list
        // stays small. Never waits for native work under this lock.
        reap_finished(&mut inner);
        let unit = self.gate.begin();
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _unit = unit;
                work();
            })
            .map_err(|_| "worker could not start")?;
        inner.threads.push(handle);
        Ok(())
    }
    pub fn close(&self) -> Result<(), String> {
        self.inner
            .lock()
            .map_err(|_| "worker ownership unavailable")?
            .closed = true;
        Ok(())
    }
    pub fn drain(&self) -> Result<(), String> {
        self.drain_within(DRAIN_DEADLINE)
    }
    fn drain_within(&self, budget: Duration) -> Result<(), String> {
        self.close()?;
        // Sleeps on the condition variable until the last worker or permit ends.
        let idle = self.gate.wait_idle(Instant::now() + budget);
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "worker ownership unavailable")?;
        if idle {
            // Every worker body has ended (its unit dropped), so these joins only
            // wait out thread teardown.
            for handle in std::mem::take(&mut inner.threads) {
                if handle.join().is_err() {
                    inner.failed = true;
                }
            }
        } else {
            reap_finished(&mut inner);
        }
        if inner.failed {
            return Err("worker completion failed; ownership retained".into());
        }
        if idle && inner.threads.is_empty() {
            return Ok(());
        }
        Err("workers still draining; retry retained ownership".into())
    }
}

/// Joins every worker whose thread already ended; running ones stay owned.
fn reap_finished(inner: &mut Inner) {
    let mut index = 0;
    while index < inner.threads.len() {
        if inner.threads[index].is_finished() {
            if inner.threads.swap_remove(index).join().is_err() {
                inner.failed = true;
            }
        } else {
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn drain_of_an_idle_group_returns_at_once() {
        let group = WorkerGroup::default();
        let started = Instant::now();
        assert_eq!(group.drain(), Ok(()));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn drain_wakes_when_the_last_worker_ends_and_joins_it() {
        let group = WorkerGroup::default();
        let (release, gate) = mpsc::channel::<()>();
        group
            .spawn_named("test-worker", move || {
                let _ = gate.recv();
            })
            .unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            let _ = release.send(());
        });
        let started = Instant::now();
        assert_eq!(group.drain_within(Duration::from_secs(10)), Ok(()));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "drain must end when the worker does, not at its deadline"
        );
        assert!(group.inner.lock().unwrap().threads.is_empty());
        releaser.join().unwrap();
    }

    #[test]
    fn stuck_worker_times_out_and_ownership_is_retained_for_retry() {
        let group = WorkerGroup::default();
        let (release, gate) = mpsc::channel::<()>();
        group
            .spawn(move || {
                let _ = gate.recv();
            })
            .unwrap();
        let started = Instant::now();
        assert_eq!(
            group.drain_within(Duration::from_millis(60)),
            Err("workers still draining; retry retained ownership".to_string())
        );
        assert!(started.elapsed() >= Duration::from_millis(50));
        assert_eq!(group.inner.lock().unwrap().threads.len(), 1, "still owned");
        release.send(()).unwrap();
        assert_eq!(group.drain_within(Duration::from_secs(10)), Ok(()));
    }

    #[test]
    fn live_permit_holds_the_drain_until_dropped() {
        let group = WorkerGroup::default();
        let permit = group.enter().unwrap();
        assert!(group.drain_within(Duration::from_millis(40)).is_err());
        assert!(group.enter().is_err(), "admission stays closed");
        drop(permit);
        assert_eq!(group.drain_within(Duration::from_secs(5)), Ok(()));
    }

    #[test]
    fn panicking_worker_fails_the_drain_without_hanging_it() {
        let group = WorkerGroup::default();
        group.spawn(|| panic!("expected test panic")).unwrap();
        assert_eq!(
            group.drain_within(Duration::from_secs(5)),
            Err("worker completion failed; ownership retained".to_string())
        );
    }

    #[test]
    fn spawn_is_refused_after_close() {
        let group = WorkerGroup::default();
        group.close().unwrap();
        assert!(group.spawn(|| {}).is_err());
    }

    #[test]
    fn production_source_waits_on_a_condvar_and_names_its_threads() {
        let source = include_str!("shutdown_workers.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        assert!(production.len() < source.len(), "test marker found");
        assert!(!production.contains("sleep("), "no polling sleeps");
        assert!(production.contains("wait_timeout("));
        assert!(production.contains(".name(name.into())"));
    }
}
