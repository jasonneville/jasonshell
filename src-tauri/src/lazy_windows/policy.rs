//! Pure state machine of the lazy window registry.
//!
//! `std` only: no `tauri`, no `windows`, no clock and no threads. The glue
//! (`lazy_windows.rs`) owns the UI-thread hop, the monotonic clock (`Millis`) and all
//! I/O. Every method is synchronous and total; an unknown label is never a panic.
//!
//! Phases per label: `Absent -> Creating -> AwaitingReady -> Ready -> Destroying -> Absent`.
//! `destroyed` (a real window destroy, whatever the cause) resets any phase to `Absent` when
//! the instance matches. `begin_exit` makes `ensure`/`open` refuse and store nothing, while
//! `hide`/`query`/`ready`/`destroyed` keep working so shutdown can drain.
//!
//! The registry is pessimistic about teardown: only the stateless subset
//! (see `is_stateless`) can ever become due, only while hidden, with no pending open,
//! and exactly at the threshold.
#![cfg_attr(test, allow(dead_code))]

/// Nonzero, unique across all labels, never reused inside one registry.
pub type InstanceId = u64;
/// Caller-supplied monotonic milliseconds.
pub type Millis = u64;

/// Bounded wait for the renderer's `surface_ready`, measured from `created`.
pub const READY_FALLBACK_MS: Millis = 1_500;
/// A stateless flyout that stays hidden this long is destroyed.
pub const IDLE_TEARDOWN_MS: Millis = 600_000;

/// Built at startup and never governed by the registry. Pinned by the partition tests; the
/// startup builders in `shell_windows` are the production owner of this set.
#[allow(dead_code)]
pub const EAGER_LABELS: &[&str] = &[
    "top-bar",
    "bottom-bar",
    "search-panel",
    "context-menu-overlay",
    "speech-indicator",
    "quick-command-notification",
];

/// Created on first use through the registry.
pub const LAZY_LABELS: &[&str] = &[
    "task-preview",
    "stack-popup",
    "process-manager",
    "quick-launch-panel",
    "task-gallery",
    "settings-panel",
    "tray-panel",
    "terminal-panel",
    "command-panel",
    "audio-panel",
    "speech-history-panel",
    "calendar-panel",
    "notification-center",
    "island-panel",
    "network-card",
];

/// Stateless subset of [`LAZY_LABELS`]: nothing in these windows outlives a close.
/// Terminal sessions, the stack browser, Settings drafts, command runs and the process
/// manager's telemetry all live in (or are keyed to) their window, so they are excluded.
pub const IDLE_TEARDOWN_LABELS: &[&str] = &[
    "audio-panel",
    "calendar-panel",
    "notification-center",
    "island-panel",
    "tray-panel",
    "speech-history-panel",
    "quick-launch-panel",
];

/// Kept-alive windows (not in [`IDLE_TEARDOWN_LABELS`]) that the user opens from the bar and that
/// are built shortly after startup, hidden, so the first click finds a ready renderer. This restores
/// the pre-lazy first-click latency for roughly 50 MiB each. Never a stateless flyout: an idle
/// teardown would destroy the prewarmed window again.
/// H3: the hover surfaces (`task-preview`, `task-gallery`) are prewarmed too so the first hover
/// does not pay a WebView2 boot.
pub const PREWARM_LABELS: &[&str] = &[
    "stack-popup",
    "command-panel",
    "task-preview",
    "task-gallery",
];
/// Quiet period after startup before the first prewarm, so it never competes with the eager windows.
pub const PREWARM_DELAY_MS: Millis = 4_000;
/// Pause after each window a prewarm actually built, so two WebView2 boots never overlap.
pub const PREWARM_STAGGER_MS: Millis = 1_500;

/// Whether `label` is a stateless flyout (nothing in it outlives a close), so it may be torn down
/// and rebuilt without losing anything.
pub fn is_stateless(label: &str) -> bool {
    IDLE_TEARDOWN_LABELS.contains(&label)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub ready_fallback_ms: Millis,
    pub idle_teardown_ms: Millis,
}

impl Config {
    pub const DEFAULT: Config = Config {
        ready_fallback_ms: READY_FALLBACK_MS,
        idle_teardown_ms: IDLE_TEARDOWN_MS,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Exiting,
    NotLazy,
}

/// Creation without a pending open (`lazy_windows::prepare`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnsureStep {
    /// The caller must create the window, then `created()` or `create_failed()`.
    Create {
        instance: InstanceId,
    },
    /// Another caller is creating (single flight): wait, never create.
    InFlight {
        instance: InstanceId,
    },
    /// The window exists (awaiting its renderer, or ready).
    Exists {
        instance: InstanceId,
    },
    /// Teardown in progress: retry after `destroyed()`.
    Destroying {
        instance: InstanceId,
    },
    Refused(Refusal),
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenStep<P> {
    /// The payload is stored as pending; the caller creates the window.
    Create { instance: InstanceId },
    /// The renderer is not ready: the payload is pending and the older one dropped.
    Queued {
        instance: InstanceId,
        superseded: Option<P>,
    },
    /// The renderer is ready: deliver now.
    Deliver { instance: InstanceId, payload: P },
    /// Nothing stored; retry after `destroyed()`.
    Destroying { instance: InstanceId },
    /// Nothing stored.
    Refused(Refusal),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadyStep<P> {
    /// Unknown label, stale or unknown instance, or not created yet.
    Ignored,
    /// Already ready for this instance (also after the fallback fired).
    Duplicate,
    /// First ready. The pending payload is delivered exactly once.
    Ready { pending: Option<P> },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Fallback<P> {
    pub label: &'static str,
    pub instance: InstanceId,
    pub pending: Option<P>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct HideStep<P> {
    pub window_exists: bool,
    pub instance: Option<InstanceId>,
    pub cancelled: Option<P>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    pub exists: bool,
    pub ready: bool,
    pub visible: bool,
    pub instance: Option<InstanceId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Absent,
    Creating,
    AwaitingReady { created_at: Millis },
    Ready,
    Destroying,
}

struct Slot<P> {
    label: &'static str,
    phase: Phase,
    instance: InstanceId,
    pending: Option<P>,
    visible: bool,
    hidden_since: Millis,
    /// Bumped by every hide, so an open that captured it can tell a hide overtook it.
    generation: u64,
    /// Show commands that arrived (in IPC order) and have not started their body yet.
    tickets: u32,
    /// When the pending open was stored (its fallback wait starts no earlier).
    pending_since: Millis,
}

impl<P> Slot<P> {
    fn absent(label: &'static str) -> Self {
        Slot {
            label,
            phase: Phase::Absent,
            instance: 0,
            pending: None,
            visible: false,
            hidden_since: 0,
            generation: 0,
            tickets: 0,
            pending_since: 0,
        }
    }

    fn exists(&self) -> bool {
        matches!(self.phase, Phase::AwaitingReady { .. } | Phase::Ready)
    }

    fn reset(&mut self) {
        self.phase = Phase::Absent;
        self.pending = None;
        self.visible = false;
        self.hidden_since = 0;
    }

    /// Eligible for idle teardown, ignoring the clock.
    fn teardown_candidate(&self) -> bool {
        IDLE_TEARDOWN_LABELS.contains(&self.label)
            && self.exists()
            && !self.visible
            && self.pending.is_none()
    }
}

pub struct Registry<P> {
    config: Config,
    next: InstanceId,
    exiting: bool,
    slots: Vec<Slot<P>>,
}

impl<P> Registry<P> {
    pub fn new(config: Config) -> Self {
        Registry {
            config,
            next: 1,
            exiting: false,
            slots: LAZY_LABELS
                .iter()
                .map(|label| Slot::absent(label))
                .collect(),
        }
    }

    fn index(label: &str) -> Option<usize> {
        LAZY_LABELS.iter().position(|known| *known == label)
    }

    fn slot(&self, label: &str) -> Option<&Slot<P>> {
        Self::index(label).and_then(|index| self.slots.get(index))
    }

    fn slot_mut(&mut self, label: &str) -> Option<&mut Slot<P>> {
        Self::index(label).and_then(|index| self.slots.get_mut(index))
    }

    /// Starts a creation in `label`'s slot (which must be `Absent`).
    fn begin_create(&mut self, index: usize, pending: Option<P>, visible: bool) -> InstanceId {
        let instance = self.next;
        self.next = self.next.saturating_add(1);
        if let Some(slot) = self.slots.get_mut(index) {
            slot.phase = Phase::Creating;
            slot.instance = instance;
            slot.pending = pending;
            slot.visible = visible;
            slot.hidden_since = 0;
        }
        instance
    }

    pub fn ensure(&mut self, label: &str, _now: Millis) -> EnsureStep {
        let Some(index) = Self::index(label) else {
            return EnsureStep::Refused(Refusal::NotLazy);
        };
        if self.exiting {
            return EnsureStep::Refused(Refusal::Exiting);
        }
        let Some(slot) = self.slots.get(index) else {
            return EnsureStep::Refused(Refusal::NotLazy);
        };
        let instance = slot.instance;
        match slot.phase {
            Phase::Absent => EnsureStep::Create {
                instance: self.begin_create(index, None, false),
            },
            Phase::Creating => EnsureStep::InFlight { instance },
            Phase::AwaitingReady { .. } | Phase::Ready => EnsureStep::Exists { instance },
            Phase::Destroying => EnsureStep::Destroying { instance },
        }
    }

    /// Marks visible intent, cancels the idle clock and routes `payload` by phase.
    pub fn open(&mut self, label: &str, payload: P, now: Millis) -> OpenStep<P> {
        let Some(index) = Self::index(label) else {
            return OpenStep::Refused(Refusal::NotLazy);
        };
        if self.exiting {
            return OpenStep::Refused(Refusal::Exiting);
        }
        let Some(slot) = self.slots.get_mut(index) else {
            return OpenStep::Refused(Refusal::NotLazy);
        };
        let instance = slot.instance;
        match slot.phase {
            Phase::Absent => {
                let instance = self.begin_create(index, Some(payload), true);
                if let Some(slot) = self.slots.get_mut(index) {
                    slot.pending_since = now;
                }
                OpenStep::Create { instance }
            }
            Phase::Destroying => OpenStep::Destroying { instance },
            Phase::Ready => {
                slot.visible = true;
                OpenStep::Deliver { instance, payload }
            }
            Phase::Creating | Phase::AwaitingReady { .. } => {
                slot.visible = true;
                slot.pending_since = now;
                OpenStep::Queued {
                    instance,
                    superseded: slot.pending.replace(payload),
                }
            }
        }
    }

    /// `Creating -> AwaitingReady`. False for a stale creator.
    pub fn created(&mut self, label: &str, instance: InstanceId, now: Millis) -> bool {
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        if matches!(slot.phase, Phase::Creating) && slot.instance == instance {
            slot.phase = Phase::AwaitingReady { created_at: now };
            slot.hidden_since = now;
            true
        } else {
            false
        }
    }

    /// `Creating -> Absent`; hands back the dropped pending payload.
    pub fn create_failed(&mut self, label: &str, instance: InstanceId) -> Option<P> {
        let slot = self.slot_mut(label)?;
        if matches!(slot.phase, Phase::Creating) && slot.instance == instance {
            let pending = slot.pending.take();
            slot.reset();
            slot.generation += 1;
            pending
        } else {
            None
        }
    }

    pub fn ready(&mut self, label: &str, instance: InstanceId, _now: Millis) -> ReadyStep<P> {
        let Some(slot) = self.slot_mut(label) else {
            return ReadyStep::Ignored;
        };
        if slot.instance != instance {
            return ReadyStep::Ignored;
        }
        match slot.phase {
            Phase::AwaitingReady { .. } => {
                slot.phase = Phase::Ready;
                ReadyStep::Ready {
                    pending: slot.pending.take(),
                }
            }
            Phase::Ready => ReadyStep::Duplicate,
            Phase::Absent | Phase::Creating | Phase::Destroying => ReadyStep::Ignored,
        }
    }

    /// Never creates and never consumes an instance. Cancels a pending open and restarts
    /// the idle clock.
    pub fn hide(&mut self, label: &str, now: Millis) -> HideStep<P> {
        let Some(slot) = self.slot_mut(label) else {
            return HideStep {
                window_exists: false,
                instance: None,
                cancelled: None,
            };
        };
        // Every hide overtakes the shows that arrived before it, window or not.
        slot.generation += 1;
        slot.tickets = 0;
        if matches!(slot.phase, Phase::Absent) {
            return HideStep {
                window_exists: false,
                instance: None,
                cancelled: None,
            };
        }
        let cancelled = slot.pending.take();
        slot.visible = false;
        slot.hidden_since = now;
        let window_exists = slot.exists() || matches!(slot.phase, Phase::Destroying);
        HideStep {
            window_exists,
            instance: window_exists.then_some(slot.instance),
            cancelled,
        }
    }

    pub fn query(&self, label: &str) -> Query {
        let Some(slot) = self.slot(label) else {
            return Query {
                exists: false,
                ready: false,
                visible: false,
                instance: None,
            };
        };
        let exists = slot.exists();
        Query {
            exists,
            ready: matches!(slot.phase, Phase::Ready),
            visible: slot.visible && !matches!(slot.phase, Phase::Absent),
            instance: exists.then_some(slot.instance),
        }
    }

    pub fn idle_due(&self, now: Millis) -> Vec<(&'static str, InstanceId)> {
        let wait = self.config.idle_teardown_ms;
        self.slots
            .iter()
            .filter(|slot| {
                slot.teardown_candidate() && now >= slot.hidden_since.saturating_add(wait)
            })
            .map(|slot| (slot.label, slot.instance))
            .collect()
    }

    /// Revalidates that `label`/`instance` is still due, then enters `Destroying`.
    pub fn begin_teardown(&mut self, label: &str, instance: InstanceId, now: Millis) -> bool {
        let wait = self.config.idle_teardown_ms;
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        let due = slot.instance == instance
            && slot.teardown_candidate()
            && now >= slot.hidden_since.saturating_add(wait);
        if due {
            slot.phase = Phase::Destroying;
        }
        due
    }

    /// A teardown that does not wait for the idle clock: a stateless flyout built opaque is rebuilt on
    /// its next open when a backdrop became possible. Same candidate rules as the idle teardown.
    pub fn begin_rebuild(&mut self, label: &str, instance: InstanceId) -> bool {
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        let due = slot.instance == instance && slot.teardown_candidate();
        if due {
            slot.phase = Phase::Destroying;
        }
        due
    }

    /// A real window destroy. Stale instances are ignored; the instance counter survives.
    pub fn destroyed(&mut self, label: &str, instance: InstanceId) -> bool {
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        if !matches!(slot.phase, Phase::Absent) && slot.instance == instance {
            slot.reset();
            true
        } else {
            false
        }
    }

    pub fn begin_exit(&mut self) {
        self.exiting = true;
    }

    pub fn is_exiting(&self) -> bool {
        self.exiting
    }

    /// True while `label`'s window is being built (`Creating`), before it is registered as created.
    pub fn is_creating(&self, label: &str) -> bool {
        self.slot(label)
            .is_some_and(|slot| matches!(slot.phase, Phase::Creating))
    }

    /// True while `label`'s window is being torn down (creation must wait for `destroyed`).
    pub fn is_destroying(&self, label: &str) -> bool {
        self.slot(label)
            .is_some_and(|slot| matches!(slot.phase, Phase::Destroying))
    }

    /// Windows whose renderer did not report within the bound, only with an open waiting: a window with
    /// nothing pending stays `AwaitingReady` until its renderer really reports, so a later open is
    /// never delivered to a renderer that has not said it is ready. The wait runs from the later of
    /// creation and the moment the open was stored.
    pub fn fallback_due_open(&mut self, now: Millis) -> Vec<Fallback<P>> {
        let wait = self.config.ready_fallback_ms;
        let mut due = Vec::new();
        for slot in &mut self.slots {
            if let Phase::AwaitingReady { created_at } = slot.phase {
                let since = created_at.max(slot.pending_since);
                if slot.pending.is_some() && now >= since.saturating_add(wait) {
                    slot.phase = Phase::Ready;
                    due.push(Fallback {
                        label: slot.label,
                        instance: slot.instance,
                        pending: slot.pending.take(),
                    });
                }
            }
        }
        due
    }

    /// The earliest moment `fallback_due_open` or `idle_due` can next produce work, so the one
    /// timer thread sleeps exactly that long (and indefinitely when `None`).
    pub fn next_deadline(&self) -> Option<Millis> {
        let fallback = self.config.ready_fallback_ms;
        let idle = self.config.idle_teardown_ms;
        self.slots
            .iter()
            .filter_map(|slot| {
                if let Phase::AwaitingReady { created_at } = slot.phase {
                    if slot.pending.is_some() {
                        return Some(created_at.max(slot.pending_since).saturating_add(fallback));
                    }
                }
                slot.teardown_candidate()
                    .then(|| slot.hidden_since.saturating_add(idle))
            })
            .min()
    }

    /// A show command arrived (IPC order). Its body claims the ticket when it starts.
    pub fn note_show_arrival(&mut self, label: &str) {
        if let Some(slot) = self.slot_mut(label) {
            slot.tickets = slot.tickets.saturating_add(1).min(64);
        }
    }

    /// Takes one arrival ticket. False when a hide arrived after every show still waiting to
    /// start, i.e. this show was overtaken before its body began.
    pub fn claim_show(&mut self, label: &str) -> bool {
        match self.slot_mut(label) {
            Some(slot) if slot.tickets > 0 => {
                slot.tickets -= 1;
                true
            }
            _ => false,
        }
    }

    /// A show arrived whose body has not started yet.
    pub fn has_unstarted_show(&self, label: &str) -> bool {
        self.slot(label).is_some_and(|slot| slot.tickets > 0)
    }

    /// The label's hide counter: equal values mean no hide happened in between.
    pub fn generation(&self, label: &str) -> u64 {
        self.slot(label).map_or(0, |slot| slot.generation)
    }

    /// An open that captured `generation` may still run: no hide overtook it and its intent stands.
    pub fn open_is_current(&self, label: &str, generation: u64) -> bool {
        self.slot(label)
            .is_some_and(|slot| slot.generation == generation && slot.visible)
    }

    /// An open that captured `generation` failed: its visible intent ends with it, unless a hide
    /// already replaced it.
    pub fn open_failed(&mut self, label: &str, generation: u64, now: Millis) {
        if let Some(slot) = self.slot_mut(label) {
            if slot.generation == generation && slot.visible {
                slot.visible = false;
                slot.hidden_since = now;
            }
        }
    }

    /// Restarts the idle clock of a window that is not idle after all (a teardown veto), without
    /// the side effects of a hide: no generation bump, no cleared tickets, no intent change.
    pub fn touch(&mut self, label: &str, now: Millis) {
        if let Some(slot) = self.slot_mut(label) {
            if slot.exists() && !slot.visible {
                slot.hidden_since = now;
            }
        }
    }

    /// A teardown whose destroy could not be requested leaves the window alive:
    /// `Destroying -> Ready` with the idle clock restarted. False for another phase or instance.
    pub fn abort_teardown(&mut self, label: &str, instance: InstanceId, now: Millis) -> bool {
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        if matches!(slot.phase, Phase::Destroying) && slot.instance == instance {
            slot.phase = Phase::Ready;
            slot.hidden_since = now;
            true
        } else {
            false
        }
    }
}
