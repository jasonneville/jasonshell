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
pub const EAGER_LABELS: &[&str] = &["top-bar", "bottom-bar", "search-panel"];

/// Created on first use through the registry. Nothing is built at startup; only the audio, calendar, tray and quick-launch panels are warmed, on launcher hover or focus (`prewarm_panel` -> `prepare`), and the idle teardown is unchanged.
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
    "context-menu-overlay",
    "speech-indicator",
    "quick-command-notification",
];

/// A hidden kept-alive or stateless window keeps its WebView2 controller "visible" until this long
/// after it was hidden; then `IsVisible(false)` is applied (see [`INVISIBLE_LABELS`]). The delay lets
/// an exit motion finish on screen and keeps a quick close-and-reopen free of any controller churn.
pub const HIDDEN_INVISIBLE_MS: Millis = 2_000;
/// A window hidden this long gets `MemoryUsageTargetLevel = LOW` (see [`LOW_MEMORY_LABELS`]).
pub const HIDDEN_LOW_MEMORY_MS: Millis = 60_000;

/// Windows whose WebView2 controller is set invisible while hidden. A hidden renderer here has no
/// animation, timer or paint duty: everything shown is replayed by Rust on the next open. Left out on
/// purpose:
/// * the bars and the search panel (not lazy; the blank-on-hide defect of
///   `docs/archive/root-plans-2026/fullscreen-blank-scout.md`);
/// * `terminal-panel` (hidden PTY output must keep being parsed and written; an invisible page
///   throttles its timers and animation frames) and `stack-popup` (its embedded terminal);
/// * `command-panel` (a running command streams its output into the renderer while hidden);
/// * `quick-command-notification` and `speech-indicator` (overlays Rust presents on a timer or an
///   audio meter without the user opening them; they must repaint at once).
pub const INVISIBLE_LABELS: &[&str] = &[
    "task-preview",
    "process-manager",
    "quick-launch-panel",
    "task-gallery",
    "settings-panel",
    "tray-panel",
    "audio-panel",
    "speech-history-panel",
    "calendar-panel",
    "notification-center",
    "island-panel",
    "network-card",
    "context-menu-overlay",
];

/// Windows whose memory target drops to LOW once they stayed hidden for [`HIDDEN_LOW_MEMORY_MS`]. LOW
/// only trims caches; it does not suspend scripts, so the kept-alive terminal, stack and command
/// windows qualify. The two overlays that must paint at once on every use stay at NORMAL.
pub const LOW_MEMORY_LABELS: &[&str] = &[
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
    "context-menu-overlay",
];

/// Whether `label`'s controller is made invisible while it is hidden.
pub fn hides_controller(label: &str) -> bool {
    INVISIBLE_LABELS.contains(&label)
}

/// Whether `label` drops to the LOW memory target while it is hidden.
pub fn lowers_memory(label: &str) -> bool {
    LOW_MEMORY_LABELS.contains(&label)
}

/// A residency step the glue applies to a window that stayed hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// `IsVisible(false)` on the controller.
    Invisible,
    /// `MemoryUsageTargetLevel = LOW`.
    LowMemory,
}

/// What an open must undo before it replays anything: cleared by [`Registry::take_restore`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Restore {
    /// Controller `IsVisible(true)`.
    pub visible: bool,
    /// Memory target back to NORMAL.
    pub memory: bool,
}

impl Restore {
    pub fn is_empty(&self) -> bool {
        !self.visible && !self.memory
    }
}

/// Stateless subset of [`LAZY_LABELS`]: nothing in these windows outlives a close, so they are
/// destroyed after [`IDLE_TEARDOWN_MS`] hidden and rebuilt on the next open. Surfaces whose window
/// owns something that dies with it (a live DWM thumbnail, a banner in flight, live telemetry) are
/// guarded by a teardown veto (`shell_teardown_blocked`), not by being left out.
///
/// Left out because the renderer holds state Rust cannot see or replay: `terminal-panel` (PTY
/// sessions), `stack-popup` (dirty editor, embedded terminal, browse location), `command-panel`
/// (unsaved command draft, run-form values, pending input prompt) and `settings-panel` (unsaved
/// shortcut and theme drafts that only the renderer knows about; no persisted copy and no Rust-side
/// dirty signal exist yet). `process-manager` is in: its tab lives in Rust, its rows, filter and sort
/// reset on every open by design, and its telemetry is vetoed while it runs.
pub const IDLE_TEARDOWN_LABELS: &[&str] = &[
    "process-manager",
    "audio-panel",
    "calendar-panel",
    "notification-center",
    "island-panel",
    "tray-panel",
    "speech-history-panel",
    "quick-launch-panel",
    "task-preview",
    "task-gallery",
    "network-card",
    "context-menu-overlay",
    "speech-indicator",
    "quick-command-notification",
];

/// Whether `label` is a stateless flyout (nothing in it outlives a close), so it may be torn down
/// and rebuilt without losing anything.
pub fn is_stateless(label: &str) -> bool {
    IDLE_TEARDOWN_LABELS.contains(&label)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub ready_fallback_ms: Millis,
    pub idle_teardown_ms: Millis,
    pub invisible_ms: Millis,
    pub low_memory_ms: Millis,
}

impl Config {
    pub const DEFAULT: Config = Config {
        ready_fallback_ms: READY_FALLBACK_MS,
        idle_teardown_ms: IDLE_TEARDOWN_MS,
        invisible_ms: HIDDEN_INVISIBLE_MS,
        low_memory_ms: HIDDEN_LOW_MEMORY_MS,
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
    /// The controller was set invisible and an open must make it visible again.
    invisible: bool,
    /// The memory target was lowered and an open must set it back to NORMAL.
    low_memory: bool,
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
            invisible: false,
            low_memory: false,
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
        self.invisible = false;
        self.low_memory = false;
    }

    /// A live, ready, hidden window with nothing waiting to open: the only state in which its
    /// controller or memory target may be changed.
    fn stage_candidate(&self) -> bool {
        matches!(self.phase, Phase::Ready) && !self.visible && self.pending.is_none()
    }

    /// The next residency step not yet applied, with its due time.
    fn stage_deadlines(&self, config: &Config) -> [Option<(Stage, Millis)>; 2] {
        if !self.stage_candidate() {
            return [None, None];
        }
        let invisible = (hides_controller(self.label) && !self.invisible).then(|| {
            (
                Stage::Invisible,
                self.hidden_since.saturating_add(config.invisible_ms),
            )
        });
        let low = (lowers_memory(self.label) && !self.low_memory).then(|| {
            (
                Stage::LowMemory,
                self.hidden_since.saturating_add(config.low_memory_ms),
            )
        });
        [invisible, low]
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

    /// Residency steps due at `now`: a hidden, ready window whose hidden time passed a stage's delay.
    pub fn stage_due(&self, now: Millis) -> Vec<(&'static str, InstanceId, Stage)> {
        self.slots
            .iter()
            .flat_map(|slot| {
                slot.stage_deadlines(&self.config)
                    .into_iter()
                    .flatten()
                    .filter(move |(_, due)| now >= *due)
                    .map(move |(stage, _)| (slot.label, slot.instance, stage))
            })
            .collect()
    }

    /// The earliest moment [`Self::stage_due`] can next produce work (`None`: nothing pending).
    pub fn next_stage_deadline(&self) -> Option<Millis> {
        self.slots
            .iter()
            .flat_map(|slot| slot.stage_deadlines(&self.config).into_iter().flatten())
            .map(|(_, due)| due)
            .min()
    }

    /// Revalidates that `stage` is still due for `label`/`instance` and records it as applied. False
    /// (apply nothing) for a stale instance, a window that was opened again, or an applied stage.
    pub fn begin_stage(
        &mut self,
        label: &str,
        instance: InstanceId,
        stage: Stage,
        now: Millis,
    ) -> bool {
        let config = self.config;
        let Some(slot) = self.slot_mut(label) else {
            return false;
        };
        if slot.instance != instance {
            return false;
        }
        let due = slot
            .stage_deadlines(&config)
            .into_iter()
            .flatten()
            .any(|(candidate, due)| candidate == stage && now >= due);
        if due {
            match stage {
                Stage::Invisible => slot.invisible = true,
                Stage::LowMemory => slot.low_memory = true,
            }
        }
        due
    }

    /// What an open of `label` must undo before it replays anything. Clears the record, so the
    /// restore happens once; an open that never needed one gets an empty answer.
    pub fn take_restore(&mut self, label: &str) -> Restore {
        self.slot_mut(label)
            .map_or_else(Restore::default, |slot| Restore {
                visible: std::mem::take(&mut slot.invisible),
                memory: std::mem::take(&mut slot.low_memory),
            })
    }

    /// An earlier restore failed: the window still has `restore` to undo, so the next open retries.
    pub fn rearm_restore(&mut self, label: &str, restore: Restore) {
        if let Some(slot) = self.slot_mut(label) {
            if slot.exists() {
                slot.invisible |= restore.visible;
                slot.low_memory |= restore.memory;
            }
        }
    }

    /// Whether an open (or a focus) of `label` still has residency to undo.
    pub fn has_restore(&self, label: &str) -> bool {
        self.slot(label)
            .is_some_and(|slot| slot.invisible || slot.low_memory)
    }

    /// The stage is still recorded as applied for this instance of a hidden window (nothing restored
    /// it since): the UI-thread step may go ahead.
    pub fn stage_pending(&self, label: &str, instance: InstanceId, stage: Stage) -> bool {
        self.slot(label).is_some_and(|slot| {
            slot.instance == instance
                && !slot.visible
                && match stage {
                    Stage::Invisible => slot.invisible,
                    Stage::LowMemory => slot.low_memory,
                }
        })
    }

    /// A stage that was claimed (`begin_stage`) but could not be applied (window on screen, vetoed,
    /// or gone): forget the claim so it is due again after the next idle clock restart.
    pub fn abort_stage(&mut self, label: &str, instance: InstanceId, stage: Stage) {
        if let Some(slot) = self.slot_mut(label) {
            if slot.instance == instance {
                match stage {
                    Stage::Invisible => slot.invisible = false,
                    Stage::LowMemory => slot.low_memory = false,
                }
            }
        }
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
