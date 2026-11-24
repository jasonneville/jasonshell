//! COM apartment threads for shell work (RS-08, hardened in tier 2).
//!
//! Two kinds of apartment thread exist, and they are deliberately different:
//!
//! * **Persistent workers** ([`sta`], [`mta`]): one long-lived thread each, a
//!   bounded FIFO queue, a COM apartment owned for the thread's whole life. They
//!   are for *short, non-interactive* work only: shell link resolution, icon
//!   extraction, audio endpoint calls. The STA worker pumps its message queue
//!   (`MsgWaitForMultipleObjectsEx`) while idle and between jobs, so COM objects
//!   it owns can answer incoming cross-apartment calls.
//! * **Interactive STA calls** ([`run_interactive`]): `ShellExecute` with a UAC
//!   or SmartScreen prompt, the Open With picker, property sheets and URL
//!   handlers can block for as long as the user takes to answer. Each call gets
//!   its own bounded STA thread (a small fixed number may run at once), so one
//!   open prompt never stalls an unrelated launch, and the shared worker stays
//!   free for link/icon work.
//!
//! Callers are blocking (they run inside `run_blocking`) and every wait is
//! bounded. Shutdown closes the queue under the same mutex that guards enqueue,
//! so a job is either accepted before shutdown (and runs) or rejected.
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
};

/// Queue depth. A full queue rejects instead of blocking the caller forever.
const QUEUE_DEPTH: usize = 64;
/// How long a caller waits for queue space before giving up.
const ENQUEUE_TIMEOUT: Duration = Duration::from_secs(5);
/// Upper bound a caller waits for a short job on a persistent worker. Link and
/// icon work finishes in milliseconds; a worker stuck this long is reported
/// instead of hanging the caller (the job still completes on its own).
const SHORT_JOB_TIMEOUT: Duration = Duration::from_secs(30);
/// After an interactive job returns, its thread keeps pumping messages for this
/// long so asynchronous shell handlers it started can finish.
const INTERACTIVE_LINGER: Duration = Duration::from_millis(1500);

type Job = Box<dyn FnOnce() + Send + 'static>;

thread_local! {
    /// Set on every thread that owns a single-threaded apartment created here, so
    /// work that re-enters runs inline instead of deadlocking on its own queue.
    static OWNS_STA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Name of the persistent worker running on this thread.
    static CURRENT_WORKER: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Apartment {
    Sta,
    Mta,
}

#[derive(Default)]
struct WorkerState {
    queue: VecDeque<Job>,
    started: bool,
    /// Set under the lock by `shutdown`; checked under the same lock on enqueue
    /// and start, so no job can slip in (or a thread start) after shutdown.
    closed: bool,
    /// Worker thread has exited (apartment failure or after shutdown drain).
    exited: bool,
    /// Auto-reset event the STA worker waits on next to its message queue.
    wake_event: isize,
}

pub struct ComWorker {
    name: &'static str,
    apartment: Apartment,
    state: Mutex<WorkerState>,
    changed: Condvar,
}

enum Enqueue {
    Queued,
    Full(Job),
}

impl ComWorker {
    const fn new(name: &'static str, apartment: Apartment) -> Self {
        Self {
            name,
            apartment,
            state: Mutex::new(WorkerState {
                queue: VecDeque::new(),
                started: false,
                closed: false,
                exited: false,
                wake_event: 0,
            }),
            changed: Condvar::new(),
        }
    }

    /// Queues `job`, starting the worker thread on first use. Everything happens
    /// under the state mutex, which `shutdown` also takes.
    fn enqueue(&'static self, job: Job) -> Result<Enqueue, String> {
        let mut state = lock(&self.state);
        if state.closed {
            return Err(format!("{} is shut down", self.name));
        }
        if state.exited {
            return Err(format!("{} is not running", self.name));
        }
        if !state.started {
            if self.apartment == Apartment::Sta {
                // SAFETY: plain auto-reset event; closed by the worker thread.
                let event = unsafe { CreateEventW(None, false, false, None) }.map_err(|error| {
                    format!("{} could not create its wake event: {error}", self.name)
                })?;
                state.wake_event = event.0 as isize;
            }
            let name = self.name;
            std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || worker_main(self))
                .map_err(|error| {
                    if state.wake_event != 0 {
                        // SAFETY: handle created above and not shared yet.
                        unsafe {
                            let _ = CloseHandle(HANDLE(state.wake_event as *mut _));
                        }
                        state.wake_event = 0;
                    }
                    format!("{name} could not start: {error}")
                })?;
            state.started = true;
        }
        if state.queue.len() >= QUEUE_DEPTH {
            return Ok(Enqueue::Full(job));
        }
        state.queue.push_back(job);
        signal_wake_event(&state);
        drop(state);
        self.changed.notify_one();
        Ok(Enqueue::Queued)
    }

    /// Runs `operation` on the worker's apartment and waits (bounded) for the
    /// result. For short, non-interactive jobs only.
    pub fn run<T, F>(&'static self, operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        self.run_with_timeout(SHORT_JOB_TIMEOUT, operation)
    }

    pub(crate) fn run_with_timeout<T, F>(
        &'static self,
        wait: Duration,
        operation: F,
    ) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let name = self.name;
        if CURRENT_WORKER.with(|current| current.get() == name) {
            return catch_unwind(AssertUnwindSafe(operation))
                .unwrap_or_else(|_| Err(format!("{name} operation panicked")));
        }
        let (result_sender, result_receiver) = std::sync::mpsc::channel::<Result<T, String>>();
        let mut job: Option<Job> = Some(Box::new(move || {
            let outcome = catch_unwind(AssertUnwindSafe(operation))
                .unwrap_or_else(|_| Err(format!("{name} operation panicked")));
            let _ = result_sender.send(outcome);
        }));
        let deadline = Instant::now() + ENQUEUE_TIMEOUT;
        loop {
            let pending = job.take().ok_or_else(|| format!("{name} job vanished"))?;
            match self.enqueue(pending)? {
                Enqueue::Queued => break,
                Enqueue::Full(returned) => {
                    if Instant::now() >= deadline {
                        return Err(format!("{name} queue is full"));
                    }
                    job = Some(returned);
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        result_receiver
            .recv_timeout(wait)
            .map_err(|error| match error {
                std::sync::mpsc::RecvTimeoutError::Timeout => {
                    format!("{name} did not answer in time")
                }
                std::sync::mpsc::RecvTimeoutError::Disconnected => {
                    format!("{name} dropped the operation")
                }
            })?
    }

    /// Closes the queue permanently. The worker finishes jobs already accepted,
    /// uninitializes COM and exits; later calls are rejected.
    pub fn shutdown(&self) {
        {
            let mut state = lock(&self.state);
            state.closed = true;
            signal_wake_event(&state);
        }
        self.changed.notify_all();
    }

    #[cfg(test)]
    fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }
}

/// Signals the STA worker's wake event. Always called with the state mutex held:
/// the worker closes the handle under the same mutex, so it cannot be a stale
/// or recycled handle here.
fn signal_wake_event(state: &WorkerState) {
    if state.wake_event != 0 {
        // SAFETY: live event handle guarded by the state mutex (see above).
        unsafe {
            let _ = SetEvent(HANDLE(state.wake_event as *mut _));
        }
    }
}

fn pump_pending_messages() {
    let mut message = MSG::default();
    // SAFETY: standard message pump on the thread that owns the apartment.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Pumps messages for `duration` (used after interactive jobs).
fn pump_messages_for(duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        pump_pending_messages();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        // SAFETY: waits only on the thread's own message queue.
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(
                None,
                remaining.as_millis().min(u32::MAX as u128 - 1) as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
    }
}

fn worker_main(worker: &'static ComWorker) {
    let name = worker.name;
    CURRENT_WORKER.with(|current| current.set(name));
    let model = match worker.apartment {
        Apartment::Sta => {
            OWNS_STA.with(|owns| owns.set(true));
            COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE
        }
        Apartment::Mta => COINIT_MULTITHREADED,
    };
    // SAFETY: balanced by the CoUninitialize below on this same thread.
    let initialized = unsafe { CoInitializeEx(None, model).is_ok() };
    if !initialized {
        tracing::warn!(worker = name, "COM apartment initialization failed");
        let mut state = lock(&worker.state);
        state.exited = true;
        // Dropped jobs disconnect their result channels, failing callers fast.
        state.queue.clear();
        drop(state);
        close_wake_event(worker);
        return;
    }
    loop {
        let next = {
            let mut state = lock(&worker.state);
            loop {
                if let Some(job) = state.queue.pop_front() {
                    break Some(job);
                }
                if state.closed {
                    break None;
                }
                match worker.apartment {
                    Apartment::Mta => {
                        state = worker
                            .changed
                            .wait(state)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                    Apartment::Sta => {
                        let event = state.wake_event;
                        drop(state);
                        wait_pumping(event);
                        state = lock(&worker.state);
                    }
                }
            }
        };
        let Some(job) = next else { break };
        job();
        if worker.apartment == Apartment::Sta {
            pump_pending_messages();
        }
    }
    lock(&worker.state).exited = true;
    close_wake_event(worker);
    // SAFETY: matches the successful CoInitializeEx above.
    unsafe { CoUninitialize() };
}

/// Blocks until the wake event is signalled or window messages arrive, pumping
/// them so objects owned by this apartment can receive COM calls.
fn wait_pumping(event: isize) {
    pump_pending_messages();
    let handles = [HANDLE(event as *mut _)];
    // SAFETY: `event` is a live auto-reset event owned by this worker; the wait
    // also wakes for input so the message pump above runs promptly.
    unsafe {
        let _ =
            MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

fn close_wake_event(worker: &ComWorker) {
    let mut state = lock(&worker.state);
    if state.wake_event != 0 {
        // SAFETY: last use; only this thread closes the handle.
        unsafe {
            let _ = CloseHandle(HANDLE(state.wake_event as *mut _));
        }
        state.wake_event = 0;
    }
}

static STA: ComWorker = ComWorker::new("jasonshell-com-sta", Apartment::Sta);
static MTA: ComWorker = ComWorker::new("jasonshell-com-mta-audio", Apartment::Mta);
static PROPERTIES: ComWorker = ComWorker::new("jasonshell-com-sta-properties", Apartment::Sta);

/// Persistent single-threaded-apartment worker for **short, non-interactive**
/// work: shell links, icon extraction. Never put `ShellExecute` here; use
/// [`run_interactive`].
pub fn sta() -> &'static ComWorker {
    &STA
}

/// Multi-threaded-apartment worker for audio endpoint (MMDevice/WASAPI) calls.
pub fn mta() -> &'static ComWorker {
    &MTA
}

/// Dedicated STA for property sheets. Its thread lives for the whole process
/// and pumps messages whenever it is idle, so a property sheet it launched is
/// never torn down by a timer, and open sheets use none of the launch budget.
/// The launch call itself returns quickly (no `SEE_MASK_NOASYNC`): the sheet
/// is owned by the shell thread the call created, which needs this apartment
/// to stay alive and pumping.
pub fn properties() -> &'static ComWorker {
    &PROPERTIES
}

/// Budget class of an interactive launch. Elevated (`runas`) launches wait on a
/// UAC prompt, so they never share a budget with ordinary launches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaunchClass {
    Launch,
    Elevated,
}

impl LaunchClass {
    fn index(self) -> usize {
        match self {
            LaunchClass::Launch => 0,
            LaunchClass::Elevated => 1,
        }
    }
}

/// Interactive jobs that may run at once per class. Blocked prompts count too,
/// but the cap is far above what a person can have open, so a handful of
/// unanswered dialogs never rejects a plain launch.
const MAX_RUNNING_PER_CLASS: usize = 16;
/// How long a caller waits for a free slot before giving up.
const SLOT_WAIT: Duration = Duration::from_secs(5);

struct Slots {
    running: Mutex<[usize; 2]>,
    freed: Condvar,
}

static SLOTS: Slots = Slots {
    running: Mutex::new([0, 0]),
    freed: Condvar::new(),
};

/// One running interactive job. Released when the job RETURNS (not after the
/// post-job message pump), so back-to-back launches never see a stale slot.
struct Permit(LaunchClass);

impl Permit {
    fn acquire(class: LaunchClass, wait: Duration, limit: usize) -> Result<Self, String> {
        let deadline = Instant::now() + wait;
        let mut running = lock(&SLOTS.running);
        loop {
            if running[class.index()] < limit {
                running[class.index()] += 1;
                return Ok(Self(class));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("no free slot for another shell operation".to_string());
            }
            running = SLOTS
                .freed
                .wait_timeout(running, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut running = lock(&SLOTS.running);
        running[self.0.index()] = running[self.0.index()].saturating_sub(1);
        drop(running);
        SLOTS.freed.notify_all();
    }
}

/// Runs an interactive shell operation (`ShellExecute` that may show UAC,
/// SmartScreen, an Open With picker or a URL handler) on its own STA thread and
/// waits at most `wait` for the result. Property sheets use [`properties`].
///
/// After the job returns, the slot is released and the thread keeps pumping
/// messages for [`INTERACTIVE_LINGER`] so asynchronous shell handlers it started
/// can finish. A job blocked on a prompt occupies one slot of its class; it never
/// delays the persistent worker or another launch.
pub fn run_interactive<T, F>(
    name: &'static str,
    class: LaunchClass,
    wait: Duration,
    operation: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    if OWNS_STA.with(|owns| owns.get()) {
        // Already inside an apartment created here: run inline.
        return catch_unwind(AssertUnwindSafe(operation))
            .unwrap_or_else(|_| Err(format!("{name} operation panicked")));
    }
    let permit = Permit::acquire(class, SLOT_WAIT, MAX_RUNNING_PER_CLASS)
        .map_err(|error| format!("{name}: {error}"))?;
    let (result_sender, result_receiver) = std::sync::mpsc::channel::<Result<T, String>>();
    std::thread::Builder::new()
        .name(format!("jasonshell-sta-interactive-{name}"))
        .spawn(move || {
            OWNS_STA.with(|owns| owns.set(true));
            // SAFETY: balanced by the CoUninitialize below on this same thread.
            let initialized = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok()
            };
            let outcome = if initialized {
                catch_unwind(AssertUnwindSafe(operation))
                    .unwrap_or_else(|_| Err(format!("{name} operation panicked")))
            } else {
                Err(format!("{name} could not initialize COM"))
            };
            // The slot is free as soon as the job returned.
            drop(permit);
            let _ = result_sender.send(outcome);
            if initialized {
                pump_messages_for(INTERACTIVE_LINGER);
                // SAFETY: matches the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        })
        .map_err(|error| format!("{name} could not start: {error}"))?;
    match result_receiver.recv_timeout(wait) {
        Ok(outcome) => outcome,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            Err(format!("{name} is still waiting on a shell prompt"))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(format!("{name} dropped the operation"))
        }
    }
}

/// Default wait for an interactive launch (long enough to answer a UAC prompt).
pub const INTERACTIVE_WAIT: Duration = Duration::from_secs(120);

/// "ShellExecute and report the result" for an ordinary launch.
pub fn run_interactive_blocking<T, F>(name: &'static str, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    run_interactive(name, LaunchClass::Launch, INTERACTIVE_WAIT, operation)
}

/// Same for `runas` launches, which have their own budget.
pub fn run_elevated_blocking<T, F>(name: &'static str, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    run_interactive(name, LaunchClass::Elevated, INTERACTIVE_WAIT, operation)
}

/// Stops the persistent workers during graceful exit.
pub fn shutdown_all() {
    STA.shutdown();
    MTA.shutdown();
    PROPERTIES.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Barrier};

    fn running(class: LaunchClass) -> usize {
        lock(&SLOTS.running)[class.index()]
    }

    /// The slot table is process-global: tests that use it must not interleave.
    static INTERACTIVE_SERIAL: Mutex<()> = Mutex::new(());

    /// Tests need `&'static` workers; leaking one small struct per test is fine.
    fn leaked(name: &'static str, apartment: Apartment) -> &'static ComWorker {
        Box::leak(Box::new(ComWorker::new(name, apartment)))
    }

    #[test]
    fn jobs_run_fifo_on_one_thread_and_panics_do_not_kill_the_worker() {
        let worker = leaked("test-sta", Apartment::Sta);
        let first = worker
            .run(|| Ok(std::thread::current().id()))
            .expect("first");
        let second = worker
            .run(|| Ok(std::thread::current().id()))
            .expect("second");
        assert_eq!(first, second, "one long-lived thread serves every call");
        assert!(worker
            .run::<(), _>(|| panic!("expected test panic"))
            .is_err());
        assert_eq!(worker.run(|| Ok(5)).expect("after panic"), 5);
        worker.shutdown();
    }

    #[test]
    fn queued_callers_run_in_enqueue_order_and_never_overlap() {
        let worker = leaked("test-order", Apartment::Mta);
        let gate = Arc::new(Barrier::new(2));
        let log = Arc::new(Mutex::new(Vec::new()));
        let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let overlap = Arc::new(AtomicBool::new(false));
        let job = |index: usize| {
            let (log, active, overlap) = (log.clone(), active.clone(), overlap.clone());
            move || {
                if active.fetch_add(1, Ordering::AcqRel) != 0 {
                    overlap.store(true, Ordering::Release);
                }
                std::thread::sleep(Duration::from_millis(5));
                lock(&log).push(index);
                active.fetch_sub(1, Ordering::AcqRel);
                Ok(())
            }
        };
        // Job 0 holds the worker while 1..8 enqueue one after another.
        let first = {
            let (gate, run) = (gate.clone(), job(0));
            std::thread::spawn(move || {
                worker.run(move || {
                    gate.wait();
                    run()
                })
            })
        };
        std::thread::sleep(Duration::from_millis(40));
        let mut queued = Vec::new();
        for index in 1..8 {
            let run = job(index);
            queued.push(std::thread::spawn(move || worker.run(run)));
            // Wait until this job is in the queue before enqueueing the next.
            let deadline = Instant::now() + Duration::from_secs(5);
            while lock(&worker.state).queue.len() < index {
                assert!(Instant::now() < deadline, "job {index} never queued");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        gate.wait();
        first.join().expect("first").expect("first result");
        for handle in queued {
            handle.join().expect("join").expect("job");
        }
        assert_eq!(*lock(&log), (0..8).collect::<Vec<_>>(), "FIFO order");
        assert!(!overlap.load(Ordering::Acquire), "jobs never overlap");
        worker.shutdown();
    }

    #[test]
    fn shutdown_rejects_new_jobs_but_finishes_accepted_ones() {
        let worker = leaked("test-shutdown", Apartment::Sta);
        let gate = Arc::new(Barrier::new(2));
        let blocker = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                worker.run(move || {
                    gate.wait();
                    std::thread::sleep(Duration::from_millis(50));
                    Ok(1)
                })
            })
        };
        gate.wait(); // the first job is running
        let queued = std::thread::spawn(move || worker.run(|| Ok(2)));
        std::thread::sleep(Duration::from_millis(20));
        worker.shutdown();
        assert!(worker.is_closed());
        let error = worker.run(|| Ok(3)).expect_err("closed worker rejects");
        assert!(error.contains("shut down"), "{error}");
        assert_eq!(blocker.join().expect("blocker"), Ok(1));
        // The queued job was accepted before shutdown: it must still run.
        assert_eq!(queued.join().expect("queued"), Ok(2));
    }

    #[test]
    fn shutdown_before_first_use_never_starts_a_thread() {
        let worker = leaked("test-late-start", Apartment::Sta);
        worker.shutdown();
        assert!(worker.run(|| Ok(())).is_err());
        assert!(!lock(&worker.state).started, "no thread after shutdown");
    }

    #[test]
    fn full_queue_rejects_instead_of_hanging() {
        let worker = leaked("test-full", Apartment::Mta);
        let gate = Arc::new(Barrier::new(2));
        let held = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                worker.run(move || {
                    gate.wait();
                    gate.wait();
                    Ok(())
                })
            })
        };
        gate.wait(); // worker busy
        let fillers: Vec<_> = (0..QUEUE_DEPTH)
            .map(|_| std::thread::spawn(move || worker.run(|| Ok(()))))
            .collect();
        // Wait until the queue is full.
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&worker.state).queue.len() < QUEUE_DEPTH {
            assert!(Instant::now() < deadline, "queue did not fill");
            std::thread::sleep(Duration::from_millis(2));
        }
        let started = Instant::now();
        let error = worker
            .run_with_timeout(Duration::from_secs(1), || Ok(()))
            .expect_err("full queue");
        assert!(error.contains("queue is full"), "{error}");
        assert!(started.elapsed() < ENQUEUE_TIMEOUT + Duration::from_secs(2));
        gate.wait();
        held.join().expect("held").expect("held result");
        for filler in fillers {
            filler.join().expect("filler").expect("filler result");
        }
        worker.shutdown();
    }

    #[test]
    fn reentrant_call_on_the_worker_runs_inline() {
        let worker = leaked("test-reentrant", Apartment::Sta);
        let outer = worker
            .run(move || {
                let outer_thread = std::thread::current().id();
                let inner = worker.run(move || Ok(std::thread::current().id()))?;
                Ok((outer_thread, inner))
            })
            .expect("no deadlock");
        assert_eq!(outer.0, outer.1);
        worker.shutdown();
    }

    #[test]
    fn caller_wait_is_bounded_when_the_worker_is_stuck() {
        let worker = leaked("test-stuck", Apartment::Mta);
        let release = Arc::new(AtomicBool::new(false));
        let stuck = {
            let release = release.clone();
            std::thread::spawn(move || {
                worker.run(move || {
                    while !release.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(())
                })
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        let started = Instant::now();
        let error = worker
            .run_with_timeout(Duration::from_millis(100), || Ok(()))
            .expect_err("bounded wait");
        assert!(error.contains("did not answer in time"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
        release.store(true, Ordering::Release);
        stuck.join().expect("stuck").expect("stuck result");
        worker.shutdown();
    }

    #[test]
    fn many_instant_launches_back_to_back_never_hit_a_cap() {
        let _serial = lock(&INTERACTIVE_SERIAL);
        for index in 0..(MAX_RUNNING_PER_CLASS * 3) {
            assert_eq!(
                run_interactive_blocking("instant", move || Ok(index)),
                Ok(index)
            );
            // The slot is free the moment the job returns, not after the linger.
            assert_eq!(running(LaunchClass::Launch), 0);
        }
        let handles: Vec<_> = (0..MAX_RUNNING_PER_CLASS * 2)
            .map(|index| {
                std::thread::spawn(move || run_interactive_blocking("burst", move || Ok(index)))
            })
            .collect();
        for (index, handle) in handles.into_iter().enumerate() {
            assert_eq!(handle.join().expect("join"), Ok(index));
        }
    }

    #[test]
    fn blocked_dialogs_never_reject_a_plain_or_elevated_launch() {
        let _serial = lock(&INTERACTIVE_SERIAL);
        let blocked = 8;
        let gate = Arc::new(Barrier::new(blocked + 1));
        let holders: Vec<_> = (0..blocked)
            .map(|index| {
                let gate = gate.clone();
                std::thread::spawn(move || {
                    let job = move || {
                        gate.wait();
                        Ok(())
                    };
                    // Mixed prompts: ordinary prompts and UAC prompts.
                    if index % 2 == 0 {
                        run_interactive_blocking("blocked-launch", job)
                    } else {
                        run_elevated_blocking("blocked-runas", job)
                    }
                })
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        while running(LaunchClass::Launch) + running(LaunchClass::Elevated) < blocked {
            assert!(Instant::now() < deadline, "blocked dialogs did not start");
            std::thread::sleep(Duration::from_millis(2));
        }
        let started = Instant::now();
        assert_eq!(run_interactive_blocking("plain", || Ok(1)), Ok(1));
        assert_eq!(run_elevated_blocking("runas", || Ok(2)), Ok(2));
        assert_eq!(sta().run(|| Ok(3)).expect("shared STA"), 3);
        assert!(started.elapsed() < Duration::from_secs(5));
        gate.wait();
        for holder in holders {
            holder.join().expect("holder").expect("holder result");
        }
    }

    #[test]
    fn a_full_class_budget_gives_a_bounded_wait_and_isolates_the_other_class() {
        let _serial = lock(&INTERACTIVE_SERIAL);
        // Use a tiny limit through the same acquire path as production.
        let first = Permit::acquire(LaunchClass::Elevated, Duration::from_millis(10), 1)
            .expect("first slot");
        let started = Instant::now();
        let refused = Permit::acquire(LaunchClass::Elevated, Duration::from_millis(60), 1);
        assert!(refused.is_err());
        assert!(started.elapsed() >= Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(2));
        // The ordinary budget is separate.
        let other = Permit::acquire(LaunchClass::Launch, Duration::from_millis(10), 1)
            .expect("other class unaffected");
        // A waiter is woken as soon as the slot frees.
        let waiter = std::thread::spawn(|| {
            Permit::acquire(LaunchClass::Elevated, Duration::from_secs(5), 1).map(|_| ())
        });
        std::thread::sleep(Duration::from_millis(30));
        drop(first);
        assert!(waiter.join().expect("waiter").is_ok());
        drop(other);
        assert_eq!(running(LaunchClass::Launch), 0);
        assert_eq!(running(LaunchClass::Elevated), 0);
    }

    #[test]
    fn interactive_jobs_run_in_a_pumping_sta_off_the_caller_thread() {
        let _serial = lock(&INTERACTIVE_SERIAL);
        let caller = std::thread::current().id();
        let (thread, apartment_ok) = run_interactive_blocking("apartment", || {
            // A second CoInitializeEx with another model must report a mode
            // change, proving the thread is already an apartment-threaded STA.
            let changed = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let ok = changed.0 == windows::Win32::Foundation::RPC_E_CHANGED_MODE.0;
            if changed.is_ok() {
                unsafe { CoUninitialize() };
            }
            Ok((std::thread::current().id(), ok))
        })
        .expect("interactive");
        assert_ne!(thread, caller);
        assert!(apartment_ok, "interactive thread must be an STA");
    }

    #[test]
    fn the_properties_worker_is_one_persistent_pumping_sta_outside_the_launch_budget() {
        let _serial = lock(&INTERACTIVE_SERIAL);
        let first = properties()
            .run(|| Ok(std::thread::current().id()))
            .expect("first");
        // Launch-budget activity does not touch it.
        assert_eq!(run_interactive_blocking("other", || Ok(1)), Ok(1));
        let second = properties()
            .run(|| Ok(std::thread::current().id()))
            .expect("second");
        assert_eq!(first, second, "never torn down between sheets");
        assert_eq!(running(LaunchClass::Launch), 0);
    }
}
