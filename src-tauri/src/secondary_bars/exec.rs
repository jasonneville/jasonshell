//! Registry + executor for the secondary-monitor strips, written against the [`SecondaryBarOps`] seam.
//!
//! `std` + `super::plan` + `crate::layout::Rect` only, so `tests/secondary_bars_exec.rs` and
//! `tests/secondary_bars_backoff.rs` drive it with fake ops.
//!
//! Rules (pinned by those tests):
//! - the registry `Mutex` is held only for short read/commit sections, never while an op runs;
//! - create order is build -> `ABM_NEW` -> reserve -> place-and-show, and a bar is never shown without a
//!   reservation; any failed step removes the ABM registration (when one exists) and destroys the window;
//! - exit admission is rechecked before every step; once exit is admitted no new step starts;
//! - a failed create still consumes its id, so a label is never reused;
//! - matching geometry performs zero ops (the planner plans nothing);
//! - after [`SecondaryBars::shutdown`] nothing is ever created again;
//! - ownership ([`SecondaryBars::owns`]: the registry reserved this label before building its window and has not
//!   torn it down) gates IPC and the feed; `registered` is ABM bookkeeping only ([`SecondaryBars::is_live`]);
//! - a strip whose ABM registration is gone (Explorer restart) is re-registered by the next enabled reconcile;
//! - with a backoff schedule, a device whose strip failed waits 1 s / 5 s / 30 s between create attempts and is
//!   then given up until the monitor set or the setting changes, or Explorer restarts.

use super::plan::{plan_secondary_bars, secondary_bar_id, Action, CurrentBar, PlannerMonitor};
use crate::layout::Rect;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// Production create-retry schedule per device: wait after the 1st, 2nd and 3rd failure; a 4th gives up.
pub const BACKOFF_SCHEDULE: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

/// Every side effect the executor needs. The production impl is `secondary_bars::ops::Win32Ops`.
pub trait SecondaryBarOps {
    /// Graceful exit was admitted: abort and clean up.
    fn exiting(&self) -> bool;
    /// Builds the hidden strip window for `device`; returns its HWND.
    fn build_window(&self, label: &str, device: &str) -> Result<isize, String>;
    fn abm_new(&self, hwnd: isize) -> Result<(), String>;
    /// `ABM_QUERYPOS` + `ABM_SETPOS` on the bottom edge.
    fn reserve_bottom(&self, hwnd: isize, rect: Rect) -> Result<(), String>;
    /// First placement and show, without activation.
    fn place_and_show(&self, hwnd: isize, rect: Rect) -> Result<(), String>;
    /// Re-places an existing strip.
    fn move_window(&self, hwnd: isize, rect: Rect) -> Result<(), String>;
    fn abm_remove(&self, hwnd: isize);
    fn destroy_window(&self, label: &str, hwnd: isize);
    /// Clock for the failure backoff (a seam for tests).
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[derive(Clone, Debug)]
struct Entry {
    label: String,
    device: String,
    rect: Rect,
    /// 0 while the window is being built.
    hwnd: isize,
    /// `ABM_NEW` succeeded and no Explorer restart invalidated it since.
    registered: bool,
    /// Still being created (reserved, built, registered or reserved, not shown yet).
    pending: bool,
}

#[derive(Clone, Copy, Debug)]
struct Failure {
    count: usize,
    /// `None`: given up until a reset.
    next_allowed: Option<Instant>,
}

/// What a reconcile last saw; a change resets every device's backoff (display change, setting change).
#[derive(Clone, Debug, PartialEq)]
struct Signature {
    enabled: bool,
    monitors: Vec<(String, Rect, u64, bool, bool)>,
}

impl Signature {
    fn of(enabled: bool, monitors: &[PlannerMonitor]) -> Self {
        Self {
            enabled,
            monitors: monitors
                .iter()
                .map(|monitor| {
                    (
                        monitor.device.clone(),
                        monitor.bounds,
                        monitor.scale_factor.to_bits(),
                        monitor.is_primary,
                        monitor.has_explorer_taskbar,
                    )
                })
                .collect(),
        }
    }
}

#[derive(Debug)]
struct Registry {
    entries: Vec<Entry>,
    next_id: u32,
    shut_down: bool,
    failures: HashMap<String, Failure>,
    last_seen: Option<Signature>,
}

pub struct SecondaryBars<O: SecondaryBarOps> {
    ops: O,
    registry: Mutex<Registry>,
    backoff: &'static [Duration],
}

impl<O: SecondaryBarOps> SecondaryBars<O> {
    /// Without a failure backoff: a failed device is retried by the very next reconcile.
    #[allow(dead_code)] // tests; the shell uses `with_backoff`
    pub fn new(ops: O) -> Self {
        Self::with_backoff(ops, &[])
    }

    /// With a per-device create-retry schedule (production: [`BACKOFF_SCHEDULE`]).
    pub fn with_backoff(ops: O, backoff: &'static [Duration]) -> Self {
        Self {
            ops,
            registry: Mutex::new(Registry {
                entries: Vec::new(),
                next_id: 1,
                shut_down: false,
                failures: HashMap::new(),
                last_seen: None,
            }),
            backoff,
        }
    }

    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn ops(&self) -> &O {
        &self.ops
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Plans against the live registry and applies the plan. Returns the labels whose effects failed.
    pub fn reconcile(
        &self,
        enabled: bool,
        monitors: &[PlannerMonitor],
        bottom_logical: f64,
    ) -> Vec<String> {
        let unregistered = {
            let mut registry = self.lock();
            if registry.shut_down {
                return Vec::new();
            }
            let seen = Signature::of(enabled, monitors);
            if registry.last_seen.as_ref() != Some(&seen) {
                registry.failures.clear();
                registry.last_seen = Some(seen);
            }
            if !enabled && registry.entries.is_empty() {
                return Vec::new();
            }
            registry
                .entries
                .iter()
                .filter(|entry| enabled && !entry.pending && !entry.registered)
                .map(|entry| (entry.label.clone(), entry.hwnd, entry.rect))
                .collect::<Vec<_>>()
        };
        // Explorer restarted since (or a registration was lost): register again before planning.
        let mut failed = self.reregister_entries(unregistered);
        let (current, next_id) = {
            let registry = self.lock();
            (Self::snapshot(&registry), registry.next_id)
        };
        let now = self.ops.now();
        let actions: Vec<Action> = {
            let registry = self.lock();
            plan_secondary_bars(enabled, monitors, &current, bottom_logical, next_id)
                .into_iter()
                .filter(|action| match action {
                    Action::Create { device, .. } => !Self::backing_off(&registry, device, now),
                    _ => true,
                })
                .collect()
        };
        failed.extend(self.apply(&actions));
        failed
    }

    fn backing_off(registry: &Registry, device: &str, now: Instant) -> bool {
        registry
            .failures
            .get(device)
            .is_some_and(|failure| failure.next_allowed.is_none_or(|at| now < at))
    }

    fn record_failure(&self, device: &str) {
        if self.backoff.is_empty() || device.is_empty() {
            return;
        }
        let now = self.ops.now();
        let mut registry = self.lock();
        let failure = registry
            .failures
            .entry(device.to_owned())
            .or_insert(Failure {
                count: 0,
                next_allowed: None,
            });
        failure.count += 1;
        failure.next_allowed = self
            .backoff
            .get(failure.count - 1)
            .map(|delay| now + *delay);
    }

    fn snapshot(registry: &Registry) -> Vec<CurrentBar> {
        registry
            .entries
            .iter()
            .map(|entry| CurrentBar {
                label: entry.label.clone(),
                device: entry.device.clone(),
                rect: entry.rect,
            })
            .collect()
    }

    pub fn apply(&self, actions: &[Action]) -> Vec<String> {
        let mut failed = Vec::new();
        for action in actions {
            let ok = match action {
                Action::Destroy { label } => {
                    self.destroy(label);
                    true
                }
                Action::Move { label, rect } => self.relocate(label, *rect),
                Action::Create {
                    label,
                    device,
                    rect,
                } => self.create(label, device, *rect),
            };
            if !ok {
                failed.push(action_label(action).to_owned());
            }
        }
        failed
    }

    /// Takes the entry out of the registry (so nothing else acts on it) and returns it.
    fn take(&self, label: &str) -> Option<Entry> {
        let mut registry = self.lock();
        let index = registry
            .entries
            .iter()
            .position(|entry| entry.label == label)?;
        Some(registry.entries.remove(index))
    }

    fn teardown(&self, entry: &Entry) {
        if entry.registered {
            self.ops.abm_remove(entry.hwnd);
        }
        self.ops.destroy_window(&entry.label, entry.hwnd);
    }

    fn destroy(&self, label: &str) {
        if let Some(entry) = self.take(label) {
            self.teardown(&entry);
        }
    }

    /// Existing strip moved (resolution, scale, monitor position): re-reserve, then re-place.
    fn relocate(&self, label: &str, rect: Rect) -> bool {
        let Some((hwnd, device)) = self
            .lock()
            .entries
            .iter()
            .find(|entry| entry.label == label)
            .map(|entry| (entry.hwnd, entry.device.clone()))
        else {
            return true;
        };
        if self.ops.exiting() {
            return true;
        }
        let result = self.ops.reserve_bottom(hwnd, rect).and_then(|()| {
            if self.ops.exiting() {
                return Err("exit admitted".to_owned());
            }
            self.ops.move_window(hwnd, rect)
        });
        match result {
            Ok(()) => {
                if let Some(entry) = self
                    .lock()
                    .entries
                    .iter_mut()
                    .find(|entry| entry.label == label)
                {
                    entry.rect = rect;
                }
                true
            }
            Err(_) => {
                self.destroy(label);
                // An exit-admitted abort is cleanup, not a failure.
                if self.ops.exiting() {
                    return true;
                }
                self.record_failure(&device);
                false
            }
        }
    }

    /// Applies `update` to `label` when it is still in the registry; false when it is gone.
    fn update(&self, label: &str, update: impl FnOnce(&mut Entry)) -> bool {
        match self
            .lock()
            .entries
            .iter_mut()
            .find(|entry| entry.label == label)
        {
            Some(entry) => {
                update(entry);
                true
            }
            None => false,
        }
    }

    /// Aborts a create: the entry leaves the registry and whatever was set up is undone. When a concurrent
    /// shutdown already took the entry it is torn down again here (both steps are idempotent).
    fn abort_create(&self, label: &str, hwnd: isize, registered: bool) {
        let entry = self.take(label).unwrap_or(Entry {
            label: label.to_owned(),
            device: String::new(),
            rect: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            hwnd,
            registered,
            pending: true,
        });
        self.teardown(&Entry {
            hwnd,
            registered,
            ..entry
        });
    }

    fn create(&self, label: &str, device: &str, rect: Rect) -> bool {
        {
            let mut registry = self.lock();
            if registry.shut_down {
                return true;
            }
            // The id is consumed whatever happens next.
            if let Some(id) = secondary_bar_id(label) {
                registry.next_id = registry.next_id.max(id.saturating_add(1));
            }
        }
        if self.ops.exiting() {
            return true;
        }
        {
            // Reserved before the window exists, so the renderer's first subscribe is already owned.
            let mut registry = self.lock();
            if registry.shut_down {
                return true;
            }
            registry.entries.push(Entry {
                label: label.to_owned(),
                device: device.to_owned(),
                rect,
                hwnd: 0,
                registered: false,
                pending: true,
            });
        }
        let hwnd = match self.ops.build_window(label, device) {
            Ok(hwnd) => hwnd,
            Err(_) => {
                self.take(label);
                self.record_failure(device);
                return false;
            }
        };
        if !self.update(label, |entry| entry.hwnd = hwnd) {
            // Shutdown took the reservation while the window was being built.
            self.ops.destroy_window(label, hwnd);
            return true;
        }
        if self.ops.exiting() {
            self.abort_create(label, hwnd, false);
            return true;
        }
        if self.ops.abm_new(hwnd).is_err() {
            self.abort_create(label, hwnd, false);
            self.record_failure(device);
            return false;
        }
        if !self.update(label, |entry| entry.registered = true) {
            // Shutdown took the entry before it was marked registered: remove the fresh registration too.
            self.abort_create(label, hwnd, true);
            return true;
        }
        for step in [Step::Reserve, Step::Show] {
            if self.ops.exiting() {
                self.abort_create(label, hwnd, true);
                return true;
            }
            let result = match step {
                Step::Reserve => self.ops.reserve_bottom(hwnd, rect),
                Step::Show => self.ops.place_and_show(hwnd, rect),
            };
            if result.is_err() {
                self.abort_create(label, hwnd, true);
                self.record_failure(device);
                return false;
            }
        }
        if self.update(label, |entry| entry.pending = false) {
            self.lock().failures.remove(device);
        }
        true
    }

    /// The registry created (reserved) this label and has not torn it down. Gates IPC and the state feed.
    pub fn owns(&self, label: &str) -> bool {
        self.lock().entries.iter().any(|entry| entry.label == label)
    }

    /// ABM bookkeeping: registered (`ABM_NEW` done, not invalidated by an Explorer restart) and not destroyed.
    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn is_live(&self, label: &str) -> bool {
        self.lock()
            .entries
            .iter()
            .any(|entry| entry.label == label && entry.registered)
    }

    /// Live labels, sorted.
    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn live_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self
            .lock()
            .entries
            .iter()
            .filter(|entry| entry.registered)
            .map(|entry| entry.label.clone())
            .collect();
        labels.sort_unstable();
        labels
    }

    /// Every entry, registered or not (planner input).
    pub fn current(&self) -> Vec<CurrentBar> {
        Self::snapshot(&self.lock())
    }

    /// `(label, device, hwnd)` of every shown, registered strip (fullscreen guard input).
    pub fn live_entries(&self) -> Vec<(String, String, isize)> {
        self.lock()
            .entries
            .iter()
            .filter(|entry| entry.registered && !entry.pending)
            .map(|entry| (entry.label.clone(), entry.device.clone(), entry.hwnd))
            .collect()
    }

    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn next_id(&self) -> u32 {
        self.lock().next_id
    }

    /// The earliest future instant at which a backing-off device may be retried (`None` when nothing waits, or
    /// every failing device was given up). The caller schedules a reconcile then; an expired record is never
    /// returned, so a device that disappeared cannot cause a reconcile loop.
    pub fn next_retry_at(&self) -> Option<Instant> {
        let now = self.ops.now();
        self.lock()
            .failures
            .values()
            .filter_map(|failure| failure.next_allowed)
            .filter(|at| *at > now)
            .min()
    }

    /// Forgets every failure backoff and the last-seen monitors/setting (the setting was switched off). No OS work.
    pub fn reset_backoff(&self) {
        let mut registry = self.lock();
        registry.failures.clear();
        registry.last_seen = None;
    }

    /// Explorer restarted (`TaskbarCreated`): every ABM registration is gone and every backoff resets. No OS work.
    pub fn mark_all_unregistered(&self) {
        let mut registry = self.lock();
        registry.failures.clear();
        for entry in &mut registry.entries {
            entry.registered = false;
        }
    }

    /// Registers and reserves every strip again; a strip that fails is removed and destroyed. (The shell relies on
    /// the re-registration sweep inside [`Self::reconcile`]; this is the explicit form.)
    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn reregister_all(&self) -> Vec<String> {
        let targets: Vec<(String, isize, Rect)> = {
            let registry = self.lock();
            if registry.shut_down {
                return Vec::new();
            }
            registry
                .entries
                .iter()
                .filter(|entry| !entry.pending)
                .map(|entry| (entry.label.clone(), entry.hwnd, entry.rect))
                .collect()
        };
        self.reregister_entries(targets)
    }

    fn reregister_entries(&self, targets: Vec<(String, isize, Rect)>) -> Vec<String> {
        let mut failed = Vec::new();
        for (label, hwnd, rect) in targets {
            if self.ops.exiting() {
                break;
            }
            if self.ops.abm_new(hwnd).is_err() {
                self.destroy_after_reregister_failure(&label, false);
                failed.push(label);
                continue;
            }
            if !self.update(&label, |entry| entry.registered = true) {
                self.ops.abm_remove(hwnd);
                continue;
            }
            if self.ops.exiting() || self.ops.reserve_bottom(hwnd, rect).is_err() {
                let exiting = self.ops.exiting();
                self.destroy_after_reregister_failure(&label, true);
                if !exiting {
                    failed.push(label);
                }
            }
        }
        failed
    }

    fn destroy_after_reregister_failure(&self, label: &str, registered: bool) {
        if let Some(entry) = self.take(label) {
            self.teardown(&Entry {
                registered,
                ..entry.clone()
            });
            if !self.ops.exiting() {
                self.record_failure(&entry.device);
            }
        }
    }

    /// Exit: removes each reservation, then destroys its window. Later reconciles do nothing.
    pub fn shutdown(&self) {
        let entries = {
            let mut registry = self.lock();
            registry.shut_down = true;
            std::mem::take(&mut registry.entries)
        };
        for entry in &entries {
            self.teardown(entry);
        }
    }

    /// True when the registry lock is free right now (`Mutex::try_lock` succeeds).
    #[allow(dead_code)] // tests/secondary_bars_exec.rs
    pub fn registry_unlocked(&self) -> bool {
        matches!(
            self.registry.try_lock(),
            Ok(_) | Err(TryLockError::Poisoned(_))
        )
    }
}

#[derive(Clone, Copy)]
enum Step {
    Reserve,
    Show,
}

fn action_label(action: &Action) -> &str {
    match action {
        Action::Create { label, .. } | Action::Move { label, .. } | Action::Destroy { label } => {
            label
        }
    }
}
