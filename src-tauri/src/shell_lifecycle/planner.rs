//! Pure lifecycle planner: events in, debounced and coalesced plans out.
//!
//! The planner owns no clock, no thread and no Win32 handle. The caller passes
//! `now` to every method, so tests drive time by hand and the production worker
//! drives it from `Instant::now()`.
//!
//! Safety properties (all unit-tested):
//! - bursts of display/DPI/work-area/position notifications coalesce into one
//!   `Relayout` after a quiet period, and a continuous stream is still capped;
//! - an Explorer restart (`TaskbarCreated`) produces one ordered recovery plan
//!   and bounded, backed-off retries while Explorer is coming up;
//! - while the session is locked, disconnected or suspended nothing mutating is
//!   planned; unlock/connect/resume produce one full resync;
//! - `WM_ENDSESSION(TRUE)` produces one exclusive restore plan and then the
//!   planner goes inert;
//! - a pathological ping-pong with another AppBar cannot make the shell rewrite
//!   its layout faster than a bounded rate (loop breaker).

use super::events::LifecycleEvent;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Quiet period that coalesces display/DPI/work-area/position bursts.
pub const DISPLAY_DEBOUNCE: Duration = Duration::from_millis(250);
/// A continuous stream of such events still fires at least this often.
pub const DISPLAY_MAX_WAIT: Duration = Duration::from_secs(1);
/// Explorer needs a moment after `TaskbarCreated` before it accepts AppBars.
pub const EXPLORER_RESTART_DELAY: Duration = Duration::from_millis(500);
pub const EXPLORER_RESTART_MAX_WAIT: Duration = Duration::from_secs(2);
/// Settling time after unlock/connect/resume before the full resync.
pub const RESUME_DELAY: Duration = Duration::from_millis(1000);
/// Bar `WM_WINDOWPOSCHANGED` notifications are forwarded at most this often.
pub const BAR_POSITION_FORWARD_DELAY: Duration = Duration::from_millis(50);
/// Retry schedule while Explorer (or the display) is not ready yet.
pub const RETRY_BACKOFF: [Duration; 5] = [
    Duration::from_millis(500),
    Duration::from_millis(1000),
    Duration::from_millis(2000),
    Duration::from_millis(4000),
    Duration::from_millis(8000),
];
/// Short coalescing delay for an explicit secondary-strip reconcile request (a settings toggle).
pub const SECONDARY_RECONCILE_DELAY: Duration = Duration::from_millis(100);
/// Attempts (including the first) before a retryable action is abandoned. The
/// slow fullscreen/taskbar guards remain the fallback after that.
pub const MAX_ATTEMPTS: u32 = 8;
/// More than `LOOP_LIMIT` layout rewrites inside `LOOP_WINDOW` trips the breaker.
pub const LOOP_WINDOW: Duration = Duration::from_secs(5);
pub const LOOP_LIMIT: usize = 3;
pub const LOOP_COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PausePollers,
    ResumePollers,
    RehideTaskbar,
    RediscoverTray,
    ReregisterShellHook,
    ReregisterAppBars,
    Relayout,
    FullscreenHint(bool),
    ForwardBarActivate {
        hwnd: isize,
        active: bool,
    },
    ForwardBarWindowPosChanged {
        hwnd: isize,
    },
    /// Reconcile the opt-in secondary-monitor strips (also done by the executor after every
    /// `Relayout`/`ReregisterAppBars`; this one answers an explicit request).
    ReconcileSecondaryBars,
    RestoreForEndSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionResult {
    /// Executed and changed the shell (counts toward the loop breaker).
    Done,
    /// Executed and found nothing to change (idempotent no-op).
    Unchanged,
    /// Not possible yet (Explorer coming up, transition busy); retry with backoff.
    Retry,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub actions: Vec<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Rehide = 0,
    Reregister = 1,
    Relayout = 2,
    Tray = 3,
    Hook = 4,
}

const KIND_ORDER: [Kind; 5] = [
    Kind::Rehide,
    Kind::Reregister,
    Kind::Relayout,
    Kind::Tray,
    Kind::Hook,
];

impl Kind {
    fn action(self) -> Action {
        match self {
            Kind::Rehide => Action::RehideTaskbar,
            Kind::Reregister => Action::ReregisterAppBars,
            Kind::Relayout => Action::Relayout,
            Kind::Tray => Action::RediscoverTray,
            Kind::Hook => Action::ReregisterShellHook,
        }
    }

    fn of(action: Action) -> Option<Kind> {
        Some(match action {
            Action::RehideTaskbar => Kind::Rehide,
            Action::ReregisterAppBars => Kind::Reregister,
            Action::Relayout => Kind::Relayout,
            Action::RediscoverTray => Kind::Tray,
            Action::ReregisterShellHook => Kind::Hook,
            _ => return None,
        })
    }

    fn is_layout(self) -> bool {
        matches!(self, Kind::Reregister | Kind::Relayout)
    }
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    due: Instant,
    first: Instant,
    attempts: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct PauseFlags {
    locked: bool,
    disconnected: bool,
    suspended: bool,
}

impl PauseFlags {
    fn any(self) -> bool {
        self.locked || self.disconnected || self.suspended
    }
}

#[derive(Debug)]
pub struct Planner {
    slots: [Option<Slot>; 5],
    taken_attempts: [u32; 5],
    pause: PauseFlags,
    pollers_target_paused: bool,
    pollers_actual_paused: bool,
    fullscreen_hint: Option<bool>,
    activates: Vec<(isize, bool)>,
    position_forwards: Vec<isize>,
    position_forward_due: Option<Instant>,
    secondary_due: Option<Instant>,
    reregister_needed: bool,
    end_session: bool,
    ended: bool,
    recent_changes: VecDeque<Instant>,
    cooldown_until: Option<Instant>,
    gave_up: u64,
}

impl Default for Planner {
    fn default() -> Self {
        Self::new()
    }
}

impl Planner {
    pub fn new() -> Self {
        Self {
            slots: [None; 5],
            taken_attempts: [0; 5],
            pause: PauseFlags::default(),
            pollers_target_paused: false,
            pollers_actual_paused: false,
            fullscreen_hint: None,
            activates: Vec::new(),
            position_forwards: Vec::new(),
            position_forward_due: None,
            secondary_due: None,
            reregister_needed: false,
            end_session: false,
            ended: false,
            recent_changes: VecDeque::new(),
            cooldown_until: None,
            gave_up: 0,
        }
    }

    #[allow(dead_code)] // diagnostic accessors, exercised by tests
    pub fn is_paused(&self) -> bool {
        self.pause.any()
    }

    #[allow(dead_code)]
    pub fn has_ended(&self) -> bool {
        self.ended
    }

    /// Retryable actions abandoned after `MAX_ATTEMPTS` (diagnostic).
    #[allow(dead_code)]
    pub fn gave_up(&self) -> u64 {
        self.gave_up
    }

    /// The pause causes the planner currently believes in (bit 0 locked, bit 1
    /// disconnected, bit 2 suspended), compared by the worker against the
    /// mailbox's lossless copy.
    pub fn pause_bits(&self) -> u8 {
        u8::from(self.pause.locked)
            | (u8::from(self.pause.disconnected) << 1)
            | (u8::from(self.pause.suspended) << 2)
    }

    /// Brings the planner's pause state in line with the authoritative bits by
    /// replaying the transitions whose events may have been dropped.
    pub fn sync_pause_bits(&mut self, truth: u8, now: Instant) {
        let mine = self.pause_bits();
        if mine == truth {
            return;
        }
        let transitions = [
            (
                0b001,
                LifecycleEvent::SessionLock,
                LifecycleEvent::SessionUnlock,
            ),
            (
                0b010,
                LifecycleEvent::SessionDisconnect,
                LifecycleEvent::SessionConnect,
            ),
            (0b100, LifecycleEvent::Suspend, LifecycleEvent::Resume),
        ];
        // Entering pauses first, leaving last, so a mixed change ends resynced.
        for (bit, enter, _) in transitions {
            if truth & bit != 0 && mine & bit == 0 {
                self.push(enter, now);
            }
        }
        for (bit, _, leave) in transitions {
            if truth & bit == 0 && mine & bit != 0 {
                self.push(leave, now);
            }
        }
    }

    /// Backstop for a lock/disconnect that the OS says is over although no
    /// unlock/connect event arrived. Suspend is deliberately kept: only a resume
    /// event ends it.
    pub fn clear_session_pause(&mut self, now: Instant) {
        let keep_suspended = self.pause_bits() & 0b100;
        self.sync_pause_bits(keep_suspended, now);
    }

    pub fn push(&mut self, event: LifecycleEvent, now: Instant) {
        if self.ended {
            return;
        }
        match event {
            LifecycleEvent::EndSession => self.end_session = true,
            LifecycleEvent::EndSessionCancelled
            | LifecycleEvent::QueryEndSession
            | LifecycleEvent::AppBarWindowArrange => {}
            LifecycleEvent::SessionLock => self.enter_pause(|flags| flags.locked = true),
            LifecycleEvent::SessionDisconnect => {
                self.enter_pause(|flags| flags.disconnected = true)
            }
            LifecycleEvent::Suspend => self.enter_pause(|flags| flags.suspended = true),
            LifecycleEvent::SessionUnlock => self.leave_pause(now, |flags| flags.locked = false),
            LifecycleEvent::SessionConnect => {
                self.leave_pause(now, |flags| flags.disconnected = false)
            }
            LifecycleEvent::Resume => self.leave_pause(now, |flags| flags.suspended = false),
            LifecycleEvent::TaskbarCreated => {
                if self.pause.any() {
                    // Explorer restarted while we were not looking: the resync
                    // must also re-register AppBars and the shell hook.
                    self.reregister_needed = true;
                } else {
                    for kind in [Kind::Rehide, Kind::Reregister, Kind::Tray, Kind::Hook] {
                        self.schedule(kind, now, EXPLORER_RESTART_DELAY, EXPLORER_RESTART_MAX_WAIT);
                    }
                }
            }
            LifecycleEvent::AppBarFullscreen(entering) => {
                if !self.pause.any() {
                    self.fullscreen_hint = Some(entering);
                }
            }
            LifecycleEvent::AppBarPosChanged | LifecycleEvent::WorkAreaChanged => {
                if !self.pause.any() {
                    self.schedule(Kind::Relayout, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                }
            }
            LifecycleEvent::DisplayChange | LifecycleEvent::DpiChanged => {
                if !self.pause.any() {
                    // The owned Explorer taskbar snapshots and the guard's
                    // monitor rectangle must be rebased before the bars move.
                    self.schedule(Kind::Rehide, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                    self.schedule(Kind::Relayout, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                }
            }
            LifecycleEvent::AppBarStateChange => {
                if !self.pause.any() {
                    self.schedule(Kind::Rehide, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                    self.schedule(Kind::Relayout, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                }
            }
            LifecycleEvent::BarActivate { hwnd, active } => {
                if !self.pause.any() {
                    match self.activates.iter_mut().find(|(known, _)| *known == hwnd) {
                        Some(entry) => entry.1 = active,
                        None => self.activates.push((hwnd, active)),
                    }
                }
            }
            LifecycleEvent::BarWindowPosChanged { hwnd } => {
                if !self.pause.any() {
                    if !self.position_forwards.contains(&hwnd) {
                        self.position_forwards.push(hwnd);
                    }
                    self.position_forward_due
                        .get_or_insert(now + BAR_POSITION_FORWARD_DELAY);
                }
            }
            LifecycleEvent::SecondaryBarsRequested => {
                // While paused the resume resync (a relayout) reconciles the strips anyway.
                if !self.pause.any() {
                    self.secondary_due
                        .get_or_insert(now + SECONDARY_RECONCILE_DELAY);
                }
            }
            LifecycleEvent::SecondaryBarsRetry { at } => {
                // While paused the resume resync reconciles anyway (and the backoff will have expired by then).
                if !self.pause.any() {
                    self.secondary_due = Some(self.secondary_due.map_or(at, |due| due.min(at)));
                }
            }
            LifecycleEvent::Overflow => {
                if self.pause.any() {
                    // Anything may have happened (including an Explorer restart)
                    // while events were being dropped: resync fully on resume.
                    self.reregister_needed = true;
                } else {
                    // Lost events may include TaskbarCreated, so be conservative:
                    // re-register the AppBars and the shell hook as well.
                    for kind in [Kind::Rehide, Kind::Reregister, Kind::Tray, Kind::Hook] {
                        self.schedule(kind, now, DISPLAY_DEBOUNCE, DISPLAY_MAX_WAIT);
                    }
                }
            }
        }
    }

    /// Earliest instant at which `poll` can return a plan, or `None` when idle.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        if self.ended {
            return None;
        }
        if self.end_session
            || self.pollers_target_paused != self.pollers_actual_paused
            || self.fullscreen_hint.is_some()
            || !self.activates.is_empty()
        {
            return Some(now);
        }
        let mut earliest: Option<Instant> = None;
        let mut consider = |due: Instant| {
            earliest = Some(earliest.map_or(due, |current| current.min(due)));
        };
        if !self.pause.any() {
            for kind in KIND_ORDER {
                if let Some(slot) = self.slots[kind as usize] {
                    consider(self.effective_due(kind, slot));
                }
            }
            if let Some(due) = self.position_forward_due {
                consider(due);
            }
            if let Some(due) = self.secondary_due {
                consider(due);
            }
        }
        earliest
    }

    /// Takes everything that is due at `now`, in canonical execution order.
    pub fn poll(&mut self, now: Instant) -> Option<Plan> {
        if self.ended {
            return None;
        }
        if self.end_session {
            self.ended = true;
            self.end_session = false;
            self.slots = [None; 5];
            self.fullscreen_hint = None;
            self.activates.clear();
            self.position_forwards.clear();
            self.position_forward_due = None;
            self.secondary_due = None;
            return Some(Plan {
                actions: vec![Action::RestoreForEndSession],
            });
        }

        let mut actions = Vec::new();
        if self.pollers_target_paused != self.pollers_actual_paused {
            self.pollers_actual_paused = self.pollers_target_paused;
            actions.push(if self.pollers_actual_paused {
                Action::PausePollers
            } else {
                Action::ResumePollers
            });
        }
        if self.pause.any() {
            return (!actions.is_empty()).then_some(Plan { actions });
        }

        let mut taken = [false; 5];
        for kind in KIND_ORDER {
            let Some(slot) = self.slots[kind as usize] else {
                continue;
            };
            if self.effective_due(kind, slot) <= now {
                taken[kind as usize] = true;
                self.taken_attempts[kind as usize] = slot.attempts;
                self.slots[kind as usize] = None;
            }
        }
        if taken[Kind::Reregister as usize] {
            // Re-registration re-reserves and re-places the bars: a pending or
            // due plain relayout is subsumed.
            taken[Kind::Relayout as usize] = false;
            self.slots[Kind::Relayout as usize] = None;
        }
        for kind in KIND_ORDER {
            if taken[kind as usize] {
                actions.push(kind.action());
            }
        }
        // After any relayout of the primary bars in the same plan.
        if self.secondary_due.is_some_and(|due| due <= now) {
            self.secondary_due = None;
            actions.push(Action::ReconcileSecondaryBars);
        }
        if let Some(entering) = self.fullscreen_hint.take() {
            actions.push(Action::FullscreenHint(entering));
        }
        for (hwnd, active) in self.activates.drain(..) {
            actions.push(Action::ForwardBarActivate { hwnd, active });
        }
        if self.position_forward_due.is_some_and(|due| due <= now) {
            self.position_forward_due = None;
            for hwnd in self.position_forwards.drain(..) {
                actions.push(Action::ForwardBarWindowPosChanged { hwnd });
            }
        }
        (!actions.is_empty()).then_some(Plan { actions })
    }

    /// Feeds back what the executor did so retries and the loop breaker work.
    pub fn report(&mut self, results: &[(Action, ActionResult)], now: Instant) {
        for (action, result) in results {
            let Some(kind) = Kind::of(*action) else {
                continue;
            };
            match result {
                ActionResult::Done => {
                    if kind.is_layout() {
                        self.note_layout_change(now);
                    }
                }
                ActionResult::Unchanged => {}
                ActionResult::Retry => {
                    let attempts = self.taken_attempts[kind as usize] + 1;
                    if attempts >= MAX_ATTEMPTS {
                        self.gave_up = self.gave_up.saturating_add(1);
                        continue;
                    }
                    // A newer event that re-scheduled this kind carries fresher
                    // intent than the retry of the stale one.
                    if self.slots[kind as usize].is_none() {
                        let backoff =
                            RETRY_BACKOFF[(attempts as usize - 1).min(RETRY_BACKOFF.len() - 1)];
                        self.slots[kind as usize] = Some(Slot {
                            due: now + backoff,
                            first: now,
                            attempts,
                        });
                    }
                }
            }
        }
    }

    fn effective_due(&self, kind: Kind, slot: Slot) -> Instant {
        match (kind.is_layout(), self.cooldown_until) {
            (true, Some(until)) => slot.due.max(until),
            _ => slot.due,
        }
    }

    fn schedule(&mut self, kind: Kind, now: Instant, debounce: Duration, max_wait: Duration) {
        let entry = &mut self.slots[kind as usize];
        match entry {
            Some(slot) if slot.attempts == 0 => {
                slot.due = (now + debounce).min(slot.first + max_wait).max(now);
            }
            _ => {
                *entry = Some(Slot {
                    due: now + debounce,
                    first: now,
                    attempts: 0,
                });
            }
        }
    }

    fn enter_pause(&mut self, mutate: impl FnOnce(&mut PauseFlags)) {
        let was_paused = self.pause.any();
        mutate(&mut self.pause);
        if !was_paused && self.pause.any() {
            self.pollers_target_paused = true;
            self.slots = [None; 5];
            self.fullscreen_hint = None;
            self.activates.clear();
            self.position_forwards.clear();
            self.position_forward_due = None;
            self.secondary_due = None;
        }
    }

    fn leave_pause(&mut self, now: Instant, mutate: impl FnOnce(&mut PauseFlags)) {
        mutate(&mut self.pause);
        if self.pause.any() {
            return;
        }
        self.pollers_target_paused = false;
        // Every resume-class event resyncs, even when the matching pause was
        // never seen (a missed suspend still ends in a resume).
        for kind in [Kind::Relayout, Kind::Rehide, Kind::Tray] {
            self.schedule(kind, now, RESUME_DELAY, RESUME_DELAY);
        }
        if std::mem::take(&mut self.reregister_needed) {
            self.schedule(Kind::Reregister, now, RESUME_DELAY, RESUME_DELAY);
            self.schedule(Kind::Hook, now, RESUME_DELAY, RESUME_DELAY);
        }
    }

    fn note_layout_change(&mut self, now: Instant) {
        self.recent_changes.push_back(now);
        while self
            .recent_changes
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) > LOOP_WINDOW)
        {
            self.recent_changes.pop_front();
        }
        if self.recent_changes.len() >= LOOP_LIMIT {
            self.cooldown_until = Some(now + LOOP_COOLDOWN);
            self.recent_changes.clear();
        }
    }
}

#[cfg(test)]
#[path = "planner_tests.rs"]
mod tests;
