//! The single lifecycle worker: drains the bounded event queue, feeds the pure
//! planner, and executes each due plan through an [`Executor`].
//!
//! One worker means plan execution is serialized and idempotent by construction:
//! two overlapping display bursts can never run two relayouts concurrently. The
//! worker holds no lock across an `execute` call; the real executor takes the
//! shell runtime lock only for short validate/commit sections (see
//! `appbar::lifecycle_ops`).

use super::events::LifecycleEvent;
use super::planner::{Action, ActionResult, Plan, Planner};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Longest the worker sleeps without looking at its stop flag.
const IDLE_WAIT: Duration = Duration::from_secs(1);
pub const QUEUE_CAPACITY: usize = 64;

const STICKY_TASKBAR_CREATED: u8 = 0b01;
const STICKY_END_SESSION: u8 = 0b10;

/// Bounded, lock-free hand-off from window procedures to the worker.
///
/// The queue is lossy by design (it must never block a window procedure), so
/// every event whose loss would be unrecoverable is also latched in an atomic
/// outside the queue: `TaskbarCreated`, `EndSession`, and the current
/// lock/disconnect/suspend state. Bar position notifications are deduplicated
/// at the sender so a drag cannot flood the queue.
pub struct Mailbox {
    tx: SyncSender<LifecycleEvent>,
    overflow: AtomicBool,
    sticky: AtomicU8,
    pause_bits: AtomicU8,
    position_pending: [AtomicIsize; 2],
}

impl Mailbox {
    pub fn channel() -> (Arc<Mailbox>, Receiver<LifecycleEvent>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(QUEUE_CAPACITY);
        (
            Arc::new(Mailbox {
                tx,
                overflow: AtomicBool::new(false),
                sticky: AtomicU8::new(0),
                pause_bits: AtomicU8::new(0),
                position_pending: [AtomicIsize::new(0), AtomicIsize::new(0)],
            }),
            rx,
        )
    }

    /// Never blocks and never takes a lock. A full queue sets a flag the worker
    /// turns into a conservative resync; latched events survive the drop.
    pub fn post(&self, event: LifecycleEvent) {
        match event {
            LifecycleEvent::TaskbarCreated => {
                self.sticky
                    .fetch_or(STICKY_TASKBAR_CREATED, Ordering::AcqRel);
            }
            LifecycleEvent::EndSession => {
                self.sticky.fetch_or(STICKY_END_SESSION, Ordering::AcqRel);
            }
            LifecycleEvent::SessionLock => {
                self.pause_bits.fetch_or(0b001, Ordering::AcqRel);
            }
            LifecycleEvent::SessionUnlock => {
                self.pause_bits.fetch_and(!0b001, Ordering::AcqRel);
            }
            LifecycleEvent::SessionDisconnect => {
                self.pause_bits.fetch_or(0b010, Ordering::AcqRel);
            }
            LifecycleEvent::SessionConnect => {
                self.pause_bits.fetch_and(!0b010, Ordering::AcqRel);
            }
            LifecycleEvent::Suspend => {
                self.pause_bits.fetch_or(0b100, Ordering::AcqRel);
            }
            LifecycleEvent::Resume => {
                self.pause_bits.fetch_and(!0b100, Ordering::AcqRel);
            }
            LifecycleEvent::BarWindowPosChanged { hwnd } => {
                if self.position_already_queued(hwnd) {
                    return;
                }
            }
            _ => {}
        }
        match self.tx.try_send(event) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                if let LifecycleEvent::BarWindowPosChanged { hwnd } = event {
                    self.release_position(hwnd);
                }
                self.overflow.store(true, Ordering::Release);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// True when a position event for this bar is already waiting in the queue;
    /// otherwise records it as queued.
    fn position_already_queued(&self, hwnd: isize) -> bool {
        if self
            .position_pending
            .iter()
            .any(|slot| slot.load(Ordering::Acquire) == hwnd)
        {
            return true;
        }
        for slot in &self.position_pending {
            if slot
                .compare_exchange(0, hwnd, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return false;
            }
        }
        false
    }

    fn release_position(&self, hwnd: isize) {
        for slot in &self.position_pending {
            let _ = slot.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    pub fn take_overflow(&self) -> bool {
        self.overflow.swap(false, Ordering::AcqRel)
    }

    /// `(taskbar_created, end_session)` latched since the last call.
    pub fn take_sticky(&self) -> (bool, bool) {
        let bits = self.sticky.swap(0, Ordering::AcqRel);
        (
            bits & STICKY_TASKBAR_CREATED != 0,
            bits & STICKY_END_SESSION != 0,
        )
    }

    /// Authoritative lock/disconnect/suspend state, independent of the queue.
    pub fn pause_bits(&self) -> u8 {
        self.pause_bits.load(Ordering::Acquire)
    }

    /// Clears the lock and disconnect causes (bits 0 and 1) only. Suspend (bit
    /// 2) is cleared by a resume event, never by a session probe: a probe that
    /// says "interactive" is also true in the instant before the machine sleeps.
    fn clear_session_bits(&self) {
        self.pause_bits.fetch_and(0b100, Ordering::AcqRel);
    }
}

/// Moves everything pending (queue plus latched state) into the planner.
pub fn drain_into_planner(
    rx: &Receiver<LifecycleEvent>,
    mailbox: &Mailbox,
    planner: &mut Planner,
    now: Instant,
) {
    while let Ok(event) = rx.try_recv() {
        if let LifecycleEvent::BarWindowPosChanged { hwnd } = event {
            mailbox.release_position(hwnd);
        }
        planner.push(event, now);
    }
    let (taskbar_created, end_session) = mailbox.take_sticky();
    if end_session {
        planner.push(LifecycleEvent::EndSession, now);
    }
    if taskbar_created {
        planner.push(LifecycleEvent::TaskbarCreated, now);
    }
    planner.sync_pause_bits(mailbox.pause_bits(), now);
    if mailbox.take_overflow() {
        planner.push(LifecycleEvent::Overflow, now);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BackstopConfig {
    /// Never second-guess a pause younger than this.
    pub min_paused: Duration,
    pub probe_interval: Duration,
    /// Consecutive "interactive" answers required before a pause is cleared.
    pub required_positives: u32,
}

impl Default for BackstopConfig {
    fn default() -> Self {
        Self {
            min_paused: Duration::from_secs(10),
            probe_interval: Duration::from_secs(5),
            required_positives: 2,
        }
    }
}

/// Backstop for a lost unlock/connect event: while paused (and only after the
/// pause has stood for `min_paused`), the OS is asked at `probe_interval`
/// whether the session is interactive; `required_positives` consecutive yeses
/// clear the lock/disconnect causes. It never clears suspend.
#[derive(Debug)]
pub struct PauseBackstop {
    config: BackstopConfig,
    paused_since: Option<Instant>,
    last_probe: Option<Instant>,
    positives: u32,
}

impl PauseBackstop {
    pub fn new(config: BackstopConfig) -> Self {
        Self {
            config,
            paused_since: None,
            last_probe: None,
            positives: 0,
        }
    }

    /// Call every loop pass with the planner's current paused state.
    pub fn observe(&mut self, paused: bool, now: Instant) {
        match (paused, self.paused_since) {
            (true, None) => {
                self.paused_since = Some(now);
                self.last_probe = None;
                self.positives = 0;
            }
            (false, Some(_)) => {
                self.paused_since = None;
                self.last_probe = None;
                self.positives = 0;
            }
            _ => {}
        }
    }

    /// When the next probe becomes due (so the worker can sleep exactly that long).
    pub fn next_due(&self) -> Option<Instant> {
        let since = self.paused_since?;
        let earliest = since + self.config.min_paused;
        Some(match self.last_probe {
            Some(last) => earliest.max(last + self.config.probe_interval),
            None => earliest,
        })
    }

    pub fn due(&self, now: Instant) -> bool {
        let Some(since) = self.paused_since else {
            return false;
        };
        now.saturating_duration_since(since) >= self.config.min_paused
            && self.last_probe.map_or(true, |last| {
                now.saturating_duration_since(last) >= self.config.probe_interval
            })
    }

    /// Records one probe answer; `true` when the pause should now be cleared.
    pub fn record_probe(&mut self, interactive: bool, now: Instant) -> bool {
        self.last_probe = Some(now);
        self.positives = if interactive { self.positives + 1 } else { 0 };
        self.positives >= self.config.required_positives
    }
}

/// Clears the lock/disconnect pause causes (never suspend) and resyncs.
pub fn clear_session_pause(planner: &mut Planner, mailbox: &Mailbox, now: Instant) {
    mailbox.clear_session_bits();
    planner.clear_session_pause(now);
}

pub trait Executor {
    fn execute(&mut self, action: Action) -> ActionResult;

    /// Whether the session is connected, unlocked and on the default desktop.
    /// Only consulted by the pause backstop, never as a suspend signal.
    fn session_is_interactive(&mut self) -> bool {
        false
    }
}

/// After this many deferrals the registration runs anyway: a taskbar that never
/// reports hidden (Explorer quirk) must not keep the AppBars unregistered forever.
pub const MAX_REGISTRATION_DEFERRALS: u32 = 3;

/// Counts consecutive plans whose re-registration was deferred because the
/// re-hide had not succeeded.
#[derive(Debug, Default)]
pub struct RegistrationGate {
    deferrals: u32,
}

pub fn run_plan(
    executor: &mut impl Executor,
    plan: &Plan,
    gate: &mut RegistrationGate,
) -> Vec<(Action, ActionResult)> {
    let mut results: Vec<(Action, ActionResult)> = Vec::with_capacity(plan.actions.len());
    for action in &plan.actions {
        // Registering AppBars against a taskbar that could not be re-hidden yet
        // only hardens a half-recovered state; wait for the next attempt, but
        // only a bounded number of times.
        let rehide_pending = results
            .iter()
            .any(|(done, result)| *done == Action::RehideTaskbar && *result == ActionResult::Retry);
        let defer = *action == Action::ReregisterAppBars
            && rehide_pending
            && gate.deferrals < MAX_REGISTRATION_DEFERRALS;
        let result = if defer {
            gate.deferrals += 1;
            ActionResult::Retry
        } else {
            if *action == Action::ReregisterAppBars {
                gate.deferrals = 0;
            }
            executor.execute(*action)
        };
        results.push((*action, result));
    }
    results
}

/// Runs the plan that is due at `now`, if any, and reports the results back.
/// Returns whether a plan ran.
pub fn pump(planner: &mut Planner, executor: &mut impl Executor, now: Instant) -> bool {
    pump_gated(planner, executor, &mut RegistrationGate::default(), now)
}

pub fn pump_gated(
    planner: &mut Planner,
    executor: &mut impl Executor,
    gate: &mut RegistrationGate,
    now: Instant,
) -> bool {
    let Some(plan) = planner.poll(now) else {
        return false;
    };
    let results = run_plan(executor, &plan, gate);
    planner.report(&results, now);
    true
}

pub struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(
        rx: Receiver<LifecycleEvent>,
        mailbox: Arc<Mailbox>,
        executor: impl Executor + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_with(rx, mailbox, executor, BackstopConfig::default())
    }

    pub fn spawn_with(
        rx: Receiver<LifecycleEvent>,
        mailbox: Arc<Mailbox>,
        mut executor: impl Executor + Send + 'static,
        backstop_config: BackstopConfig,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("jasonshell-lifecycle".into())
            .spawn(move || {
                let mut planner = Planner::new();
                let mut backstop = PauseBackstop::new(backstop_config);
                let mut gate = RegistrationGate::default();
                while !thread_stop.load(Ordering::Acquire) {
                    let now = Instant::now();
                    let wait = planner
                        .next_deadline(now)
                        .into_iter()
                        .chain(backstop.next_due())
                        .min()
                        .map_or(IDLE_WAIT, |due| due.saturating_duration_since(now))
                        .min(IDLE_WAIT);
                    match rx.recv_timeout(wait) {
                        Ok(event) => {
                            if let LifecycleEvent::BarWindowPosChanged { hwnd } = event {
                                mailbox.release_position(hwnd);
                            }
                            planner.push(event, Instant::now());
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    drain_into_planner(&rx, &mailbox, &mut planner, Instant::now());
                    let now = Instant::now();
                    backstop.observe(planner.is_paused(), now);
                    if backstop.due(now) {
                        let interactive = executor.session_is_interactive();
                        if backstop.record_probe(interactive, now) {
                            clear_session_pause(&mut planner, &mailbox, now);
                        }
                    }
                    pump_gated(&mut planner, &mut executor, &mut gate, Instant::now());
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_lifecycle::planner::MAX_ATTEMPTS;
    use LifecycleEvent as E;

    /// A tiny model of the desktop: a layout that is "applied" or not, with the
    /// echo notifications the real OS emits when the layout is rewritten.
    #[derive(Default)]
    struct World {
        desired: u32,
        applied: u32,
        relayouts: usize,
        layout_changes: usize,
        echo: Vec<LifecycleEvent>,
        explorer_up_after: Option<usize>,
        reregister_attempts: usize,
        registered: bool,
        log: Vec<Action>,
    }

    impl Executor for World {
        fn execute(&mut self, action: Action) -> ActionResult {
            self.log.push(action);
            match action {
                Action::Relayout => {
                    self.relayouts += 1;
                    if self.applied == self.desired {
                        return ActionResult::Unchanged;
                    }
                    self.applied = self.desired;
                    self.layout_changes += 1;
                    // Our own SPI_SETWORKAREA / ABM_SETPOS come back as events.
                    self.echo.push(E::WorkAreaChanged);
                    self.echo.push(E::AppBarPosChanged);
                    ActionResult::Done
                }
                Action::ReregisterAppBars => {
                    self.reregister_attempts += 1;
                    match self.explorer_up_after {
                        Some(needed) if self.reregister_attempts < needed => ActionResult::Retry,
                        _ => {
                            self.registered = true;
                            self.applied = self.desired;
                            self.echo.push(E::AppBarPosChanged);
                            ActionResult::Done
                        }
                    }
                }
                _ => ActionResult::Unchanged,
            }
        }
    }

    /// Advances a manual clock until the planner is idle (or `limit` is hit),
    /// feeding the world's echo events back in at the instant they happen.
    fn settle(
        planner: &mut Planner,
        world: &mut World,
        mut now: Instant,
        limit: Duration,
    ) -> Instant {
        let end = now + limit;
        while now <= end {
            for event in world.echo.drain(..) {
                planner.push(event, now);
            }
            let Some(due) = planner.next_deadline(now) else {
                return now;
            };
            now = due.max(now);
            pump(planner, world, now);
            now += Duration::from_millis(1);
        }
        now
    }

    #[test]
    fn display_change_converges_without_a_feedback_loop() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            desired: 2,
            applied: 1,
            ..Default::default()
        };
        planner.push(E::DisplayChange, t0);
        planner.push(E::DpiChanged, t0);

        let end = settle(&mut planner, &mut world, t0, Duration::from_secs(30));

        assert_eq!(world.layout_changes, 1, "exactly one real rewrite");
        assert_eq!(
            world.relayouts, 2,
            "one rewrite plus one idempotent verification caused by our own echo"
        );
        assert_eq!(planner.next_deadline(end), None, "quiescent afterwards");
        assert!(world.echo.is_empty());
    }

    #[test]
    fn nothing_changed_means_no_work_and_no_new_notifications() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            desired: 3,
            applied: 3,
            ..Default::default()
        };
        for step in 0..10u64 {
            planner.push(E::AppBarPosChanged, t0 + Duration::from_millis(step * 10));
        }
        let end = settle(&mut planner, &mut world, t0, Duration::from_secs(30));

        assert_eq!(
            world.relayouts, 1,
            "the burst coalesces into one verification"
        );
        assert_eq!(world.layout_changes, 0);
        assert!(world.echo.is_empty(), "a no-op must emit nothing");
        assert_eq!(planner.next_deadline(end), None);
    }

    #[test]
    fn external_change_during_the_echo_window_is_still_caught() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            desired: 2,
            applied: 1,
            ..Default::default()
        };
        planner.push(E::DisplayChange, t0);
        let mut now = settle(&mut planner, &mut world, t0, Duration::from_secs(30));
        // A genuine second display change arrives after convergence.
        world.desired = 5;
        planner.push(E::DisplayChange, now);
        now = settle(&mut planner, &mut world, now, Duration::from_secs(30));
        assert_eq!(world.applied, 5);
        assert_eq!(world.layout_changes, 2);
        assert_eq!(planner.next_deadline(now), None);
    }

    #[test]
    fn explorer_restart_retries_with_backoff_until_explorer_accepts_appbars() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            desired: 1,
            applied: 0,
            explorer_up_after: Some(4),
            ..Default::default()
        };
        planner.push(E::TaskbarCreated, t0);
        let end = settle(&mut planner, &mut world, t0, Duration::from_secs(120));

        assert!(world.registered, "re-registration eventually succeeds");
        assert_eq!(world.reregister_attempts, 4);
        assert!(world.reregister_attempts as u32 <= MAX_ATTEMPTS);
        assert_eq!(planner.gave_up(), 0);
        assert_eq!(planner.next_deadline(end), None);
        // Recovery plan order for the first attempt.
        let first: Vec<_> = world.log.iter().take(4).copied().collect();
        assert_eq!(
            first,
            vec![
                Action::RehideTaskbar,
                Action::ReregisterAppBars,
                Action::RediscoverTray,
                Action::ReregisterShellHook
            ]
        );
    }

    #[test]
    fn explorer_that_never_returns_is_abandoned_after_bounded_attempts() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            explorer_up_after: Some(usize::MAX),
            ..Default::default()
        };
        planner.push(E::TaskbarCreated, t0);
        let end = settle(&mut planner, &mut world, t0, Duration::from_secs(600));
        assert_eq!(world.reregister_attempts as u32, MAX_ATTEMPTS);
        assert_eq!(planner.gave_up(), 1);
        assert_eq!(planner.next_deadline(end), None);
    }

    #[test]
    fn lock_pauses_then_unlock_resyncs_exactly_once() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World {
            desired: 2,
            applied: 1,
            ..Default::default()
        };
        planner.push(E::SessionLock, t0);
        pump(&mut planner, &mut world, t0);
        planner.push(E::DisplayChange, t0 + Duration::from_millis(10));
        let mid = settle(
            &mut planner,
            &mut world,
            t0 + Duration::from_millis(20),
            Duration::from_secs(10),
        );
        assert_eq!(world.relayouts, 0, "no layout work while locked");

        planner.push(E::SessionUnlock, mid);
        let end = settle(&mut planner, &mut world, mid, Duration::from_secs(30));
        assert_eq!(world.layout_changes, 1);
        assert_eq!(world.applied, 2);
        assert!(world.log.contains(&Action::PausePollers));
        assert!(world.log.contains(&Action::ResumePollers));
        assert_eq!(planner.next_deadline(end), None);
    }

    #[test]
    fn end_session_runs_once_and_then_the_worker_does_nothing() {
        let t0 = Instant::now();
        let mut planner = Planner::new();
        let mut world = World::default();
        planner.push(E::EndSession, t0);
        assert!(pump(&mut planner, &mut world, t0));
        assert_eq!(world.log, vec![Action::RestoreForEndSession]);
        planner.push(E::TaskbarCreated, t0);
        planner.push(E::DisplayChange, t0);
        assert!(!pump(
            &mut planner,
            &mut world,
            t0 + Duration::from_secs(60)
        ));
        assert_eq!(world.log, vec![Action::RestoreForEndSession]);
    }

    #[test]
    fn mailbox_overflow_is_remembered_not_blocking_and_not_lost() {
        let (mailbox, rx) = Mailbox::channel();
        for _ in 0..(QUEUE_CAPACITY + 10) {
            mailbox.post(E::DisplayChange);
        }
        assert!(mailbox.take_overflow(), "overflow flag set");
        assert!(!mailbox.take_overflow(), "flag is consumed");
        assert_eq!(rx.try_iter().count(), QUEUE_CAPACITY);
    }

    #[test]
    fn real_worker_thread_executes_a_plan_and_stops_promptly() {
        use std::sync::Mutex;
        struct Recording(Arc<Mutex<Vec<Action>>>);
        impl Executor for Recording {
            fn execute(&mut self, action: Action) -> ActionResult {
                self.0.lock().unwrap().push(action);
                ActionResult::Unchanged
            }
        }
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mailbox, rx) = Mailbox::channel();
        let worker = Worker::spawn(rx, Arc::clone(&mailbox), Recording(Arc::clone(&seen))).unwrap();
        mailbox.post(E::AppBarFullscreen(true));
        let deadline = Instant::now() + Duration::from_secs(3);
        while seen.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let stopped_at = Instant::now();
        worker.stop();
        assert!(stopped_at.elapsed() < Duration::from_secs(3));
        assert_eq!(*seen.lock().unwrap(), vec![Action::FullscreenHint(true)]);
    }

    fn flood(mailbox: &Mailbox) {
        for _ in 0..(QUEUE_CAPACITY * 2) {
            mailbox.post(E::DisplayChange);
        }
    }

    #[test]
    fn dropped_unlock_is_recovered_from_the_latched_session_state() {
        let t0 = Instant::now();
        let (mailbox, rx) = Mailbox::channel();
        let mut planner = Planner::new();
        mailbox.post(E::SessionLock);
        drain_into_planner(&rx, &mailbox, &mut planner, t0);
        assert!(planner.is_paused());
        let pause = planner.poll(t0).expect("pause plan");
        assert_eq!(pause.actions, vec![Action::PausePollers]);

        flood(&mailbox);
        mailbox.post(E::SessionUnlock); // dropped: the queue is full
        drain_into_planner(&rx, &mailbox, &mut planner, t0 + Duration::from_millis(50));
        assert!(!planner.is_paused(), "the latched state must end the pause");
        let plan = planner
            .poll(t0 + Duration::from_millis(50))
            .expect("resume plan");
        assert_eq!(plan.actions, vec![Action::ResumePollers]);
    }

    #[test]
    fn dropped_lock_still_pauses_the_pollers() {
        let t0 = Instant::now();
        let (mailbox, rx) = Mailbox::channel();
        let mut planner = Planner::new();
        flood(&mailbox);
        mailbox.post(E::SessionLock); // dropped
        mailbox.post(E::Suspend); // dropped
        drain_into_planner(&rx, &mailbox, &mut planner, t0);
        assert!(planner.is_paused());
        assert_eq!(planner.pause_bits(), 0b101);
    }

    #[test]
    fn dropped_end_session_is_still_delivered_exactly_once() {
        let t0 = Instant::now();
        let (mailbox, rx) = Mailbox::channel();
        let mut planner = Planner::new();
        flood(&mailbox);
        mailbox.post(E::EndSession); // dropped from the queue, latched aside
        drain_into_planner(&rx, &mailbox, &mut planner, t0);
        let plan = planner.poll(t0).expect("end-session plan");
        assert_eq!(plan.actions, vec![Action::RestoreForEndSession]);
        assert_eq!(mailbox.take_sticky(), (false, false), "latch consumed");
    }

    #[test]
    fn dropped_taskbar_created_still_re_registers() {
        let t0 = Instant::now();
        let (mailbox, rx) = Mailbox::channel();
        let mut planner = Planner::new();
        flood(&mailbox);
        mailbox.post(E::TaskbarCreated); // dropped from the queue, latched aside
        drain_into_planner(&rx, &mailbox, &mut planner, t0);
        let plan = planner
            .poll(t0 + crate::shell_lifecycle::planner::EXPLORER_RESTART_DELAY)
            .expect("recovery plan");
        assert!(
            plan.actions.contains(&Action::ReregisterAppBars),
            "{plan:?}"
        );
        assert!(
            plan.actions.contains(&Action::ReregisterShellHook),
            "{plan:?}"
        );
    }

    #[test]
    fn bar_position_events_are_deduplicated_at_the_sender() {
        let (mailbox, rx) = Mailbox::channel();
        for _ in 0..500 {
            mailbox.post(E::BarWindowPosChanged { hwnd: 7 });
            mailbox.post(E::BarWindowPosChanged { hwnd: 9 });
        }
        assert_eq!(rx.try_iter().count(), 2, "one pending event per bar");
        assert!(
            !mailbox.take_overflow(),
            "a drag must not overflow the queue"
        );
        // Once the worker consumed them, the next notification is queued again.
        mailbox.release_position(7);
        mailbox.post(E::BarWindowPosChanged { hwnd: 7 });
        assert_eq!(rx.try_iter().count(), 1);
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn backstop_waits_for_a_standing_pause_and_two_consecutive_positives() {
        let t0 = Instant::now();
        let mut backstop = PauseBackstop::new(BackstopConfig::default());
        backstop.observe(false, t0);
        assert!(!backstop.due(t0 + secs(60)), "not paused: never probes");

        backstop.observe(true, t0 + secs(100));
        assert!(
            !backstop.due(t0 + secs(100)),
            "a fresh pause is not second-guessed"
        );
        assert!(!backstop.due(t0 + secs(109)));
        assert!(backstop.due(t0 + secs(110)));

        assert!(
            !backstop.record_probe(true, t0 + secs(110)),
            "one positive is not enough"
        );
        assert!(!backstop.due(t0 + secs(112)), "probes are spaced");
        assert!(backstop.due(t0 + secs(115)));
        assert!(
            !backstop.record_probe(false, t0 + secs(115)),
            "a negative resets the streak"
        );
        assert!(!backstop.record_probe(true, t0 + secs(120)));
        assert!(
            backstop.record_probe(true, t0 + secs(125)),
            "two in a row clear it"
        );
    }

    #[test]
    fn backstop_restarts_its_clock_for_every_new_pause() {
        let t0 = Instant::now();
        let mut backstop = PauseBackstop::new(BackstopConfig::default());
        backstop.observe(true, t0);
        assert!(backstop.due(t0 + secs(30)));
        backstop.observe(false, t0 + secs(31));
        backstop.observe(true, t0 + secs(500));
        assert!(
            !backstop.due(t0 + secs(501)),
            "last_probe/positives were reset"
        );
    }

    #[test]
    fn session_probe_never_clears_suspend_and_clears_lock_when_it_is_the_only_cause() {
        let t0 = Instant::now();
        let (mailbox, rx) = Mailbox::channel();
        let mut planner = Planner::new();
        mailbox.post(E::Suspend);
        mailbox.post(E::SessionLock);
        drain_into_planner(&rx, &mailbox, &mut planner, t0);
        clear_session_pause(&mut planner, &mailbox, t0 + secs(30));
        assert!(planner.is_paused(), "suspend survives the session probe");
        assert_eq!(mailbox.pause_bits(), 0b100);
        // The next drain must not resurrect the cleared lock from stale bits.
        drain_into_planner(&rx, &mailbox, &mut planner, t0 + secs(31));
        assert_eq!(planner.pause_bits(), 0b100);
        // Only the resume event ends it.
        mailbox.post(E::Resume);
        drain_into_planner(&rx, &mailbox, &mut planner, t0 + secs(40));
        assert!(!planner.is_paused());
    }

    /// Executor for the real-worker-loop tests: records actions and answers the
    /// session probe with a fixed value.
    struct Probed {
        seen: Arc<std::sync::Mutex<Vec<Action>>>,
        probes: Arc<std::sync::atomic::AtomicUsize>,
        interactive: bool,
    }

    impl Executor for Probed {
        fn execute(&mut self, action: Action) -> ActionResult {
            self.seen.lock().unwrap().push(action);
            ActionResult::Unchanged
        }
        fn session_is_interactive(&mut self) -> bool {
            self.probes.fetch_add(1, Ordering::SeqCst);
            self.interactive
        }
    }

    fn fast_backstop() -> BackstopConfig {
        BackstopConfig {
            min_paused: Duration::from_millis(300),
            probe_interval: Duration::from_millis(50),
            required_positives: 2,
        }
    }

    fn wait_for(deadline_ms: u64, mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_millis(deadline_ms);
        while Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    #[test]
    fn real_loop_suspend_with_an_interactive_probe_stays_paused_until_resume() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (mailbox, rx) = Mailbox::channel();
        let worker = Worker::spawn_with(
            rx,
            Arc::clone(&mailbox),
            Probed {
                seen: Arc::clone(&seen),
                probes: Arc::clone(&probes),
                interactive: true, // the session is "interactive" right before sleeping
            },
            fast_backstop(),
        )
        .unwrap();
        mailbox.post(E::Suspend);
        assert!(wait_for(2000, || seen
            .lock()
            .unwrap()
            .contains(&Action::PausePollers)));
        // Well past min_paused and several probe intervals: still paused.
        std::thread::sleep(Duration::from_millis(900));
        assert!(probes.load(Ordering::SeqCst) >= 2, "the backstop did run");
        assert!(
            !seen.lock().unwrap().contains(&Action::ResumePollers),
            "an interactive session probe must never end a suspend: {:?}",
            seen.lock().unwrap()
        );
        mailbox.post(E::Resume);
        assert!(wait_for(2000, || seen
            .lock()
            .unwrap()
            .contains(&Action::ResumePollers)));
        worker.stop();
    }

    #[test]
    fn real_loop_lock_is_not_cancelled_early_but_a_lost_unlock_is_recovered_later() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (mailbox, rx) = Mailbox::channel();
        let worker = Worker::spawn_with(
            rx,
            Arc::clone(&mailbox),
            Probed {
                seen: Arc::clone(&seen),
                probes: Arc::clone(&probes),
                interactive: true, // pretend the OS already reports unlocked
            },
            fast_backstop(),
        )
        .unwrap();
        let locked_at = Instant::now();
        mailbox.post(E::SessionLock);
        assert!(wait_for(2000, || seen
            .lock()
            .unwrap()
            .contains(&Action::PausePollers)));
        // The lock race: right after the pause nothing may cancel it.
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            probes.load(Ordering::SeqCst),
            0,
            "no probe inside min_paused"
        );
        assert!(!seen.lock().unwrap().contains(&Action::ResumePollers));
        // The unlock event was lost: after min_paused and two positives it resumes.
        assert!(wait_for(3000, || seen
            .lock()
            .unwrap()
            .contains(&Action::ResumePollers)));
        assert!(locked_at.elapsed() >= Duration::from_millis(300));
        worker.stop();
    }

    #[test]
    fn registration_is_gated_on_a_successful_rehide_in_the_same_plan() {
        struct Scripted {
            rehide: ActionResult,
            ran: Vec<Action>,
        }
        impl Executor for Scripted {
            fn execute(&mut self, action: Action) -> ActionResult {
                self.ran.push(action);
                if action == Action::RehideTaskbar {
                    self.rehide
                } else {
                    ActionResult::Done
                }
            }
        }
        let plan = Plan {
            actions: vec![
                Action::RehideTaskbar,
                Action::ReregisterAppBars,
                Action::RediscoverTray,
            ],
        };
        let mut failing = Scripted {
            rehide: ActionResult::Retry,
            ran: Vec::new(),
        };
        let mut gate = RegistrationGate::default();
        let results = run_plan(&mut failing, &plan, &mut gate);
        assert_eq!(
            failing.ran,
            vec![Action::RehideTaskbar, Action::RediscoverTray],
            "re-registration must not run while the taskbar is still showing"
        );
        assert_eq!(results[1], (Action::ReregisterAppBars, ActionResult::Retry));

        let mut healthy = Scripted {
            rehide: ActionResult::Done,
            ran: Vec::new(),
        };
        run_plan(&mut healthy, &plan, &mut RegistrationGate::default());
        assert!(healthy.ran.contains(&Action::ReregisterAppBars));
    }

    #[test]
    fn a_permanently_busy_rehide_cannot_block_registration_forever() {
        struct AlwaysBusyRehide {
            registered: usize,
        }
        impl Executor for AlwaysBusyRehide {
            fn execute(&mut self, action: Action) -> ActionResult {
                match action {
                    Action::RehideTaskbar => ActionResult::Retry,
                    Action::ReregisterAppBars => {
                        self.registered += 1;
                        ActionResult::Done
                    }
                    _ => ActionResult::Unchanged,
                }
            }
        }
        let plan = Plan {
            actions: vec![Action::RehideTaskbar, Action::ReregisterAppBars],
        };
        let mut exec = AlwaysBusyRehide { registered: 0 };
        let mut gate = RegistrationGate::default();
        for _ in 0..MAX_REGISTRATION_DEFERRALS {
            run_plan(&mut exec, &plan, &mut gate);
        }
        assert_eq!(
            exec.registered, 0,
            "deferred while the bound is not reached"
        );
        run_plan(&mut exec, &plan, &mut gate);
        assert_eq!(
            exec.registered, 1,
            "after the bound the registration runs anyway"
        );
    }
}
