//! Pure recovery policy for web-view process failures. `std` only: the glue owns COM, threads and the clock, and
//! hands in a monotonic millisecond clock.
//!
//! Rules, in order of precedence:
//!
//! * once an exit has begun, or the browser process has been reported dead, everything is ignored;
//! * a dead browser process asks for the shell's exit once per process (the glue decides about the relaunch);
//! * a crashed renderer reloads its window with escalating delays, at most three times per rolling minute per label;
//!   a fourth failure gives up until the label has been quiet for a minute;
//! * an unresponsive renderer is only reloaded on the third report within 30 s with no completed load in between;
//! * snip windows are never reloaded: their snip session is cancelled instead;
//! * every other process (frame, GPU, utility, sandbox helper) is restarted by the runtime itself: ignored.

use std::collections::HashMap;

/// Rolling window of the per-label reload budget.
pub const RELOAD_WINDOW_MS: u64 = 60_000;
/// Delay before the first, second and third reload inside one window.
pub const RELOAD_DELAYS_MS: [u64; 3] = [0, 500, 2_000];
/// Window in which unresponsive reports are counted.
pub const UNRESPONSIVE_WINDOW_MS: u64 = 30_000;
/// Reports inside the window that trigger a reload.
pub const UNRESPONSIVE_THRESHOLD: usize = 3;
/// Hard bound on per-label state.
pub const MAX_TRACKED_LABELS: usize = 64;

const SNIP_PREFIXES: [&str; 2] = ["snip-overlay-", "snip-preview-"];

/// What the web view runtime reported as failed (`0..=8`, anything else is `Other`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    BrowserExited,
    RendererExited,
    RendererUnresponsive,
    FrameRendererExited,
    GpuExited,
    UtilityExited,
    SandboxHelperExited,
    Other(i32),
}

impl FailureKind {
    pub fn from_raw(raw: i32) -> FailureKind {
        match raw {
            0 => FailureKind::BrowserExited,
            1 => FailureKind::RendererExited,
            2 => FailureKind::RendererUnresponsive,
            3 => FailureKind::FrameRendererExited,
            4 => FailureKind::UtilityExited,
            5 => FailureKind::SandboxHelperExited,
            6 => FailureKind::GpuExited,
            other => FailureKind::Other(other),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Ignore,
    Reload {
        delay_ms: u64,
    },
    CancelSnip,
    /// The browser process died: leave through the graceful exit, once per process. Whether to relaunch is the
    /// glue's decision (it owns the history file), never the policy's.
    BrowserExit,
}

#[derive(Default)]
struct LabelState {
    /// Times of the reloads still inside the window (at most `RELOAD_DELAYS_MS.len()`).
    reloads: Vec<u64>,
    /// A reload was handed out and has not been reported done: single flight.
    pending: bool,
    /// Unresponsive reports inside the window since the last load or trigger.
    unresponsive: Vec<u64>,
    /// Time of the last failure that reached this label's budget (drives the quiet period and eviction).
    last_failure: u64,
    given_up: bool,
}

pub struct Recovery {
    labels: HashMap<String, LabelState>,
    exit_begun: bool,
    browser_gone: bool,
}

/// Age of `at` as seen from `now`. A clock that went backwards reads as age 0: recent, never expired.
fn age(now: u64, at: u64) -> u64 {
    now.saturating_sub(at)
}

fn is_snip_label(label: &str) -> bool {
    SNIP_PREFIXES.iter().any(|prefix| label.starts_with(prefix))
}

impl Default for Recovery {
    fn default() -> Self {
        Self::new()
    }
}

impl Recovery {
    pub fn new() -> Recovery {
        Recovery {
            labels: HashMap::new(),
            exit_begun: false,
            browser_gone: false,
        }
    }

    /// Exit has begun (normal, update, installer, or our own browser-failure exit): everything is ignored.
    pub fn begin_exit(&mut self) {
        self.exit_begun = true;
    }

    /// Introspection for tests and the glue's own guards.
    #[allow(dead_code)]
    pub fn exit_begun(&self) -> bool {
        self.exit_begun
    }

    /// Number of labels with state; bounded by `MAX_TRACKED_LABELS`.
    #[allow(dead_code)]
    pub fn tracked_labels(&self) -> usize {
        self.labels.len()
    }

    /// The window completed a load: its unresponsive run is over.
    pub fn on_loaded(&mut self, label: &str, _now: u64) {
        if let Some(state) = self.labels.get_mut(label) {
            state.unresponsive.clear();
        }
    }

    /// The scheduled reload for `label` finished or was abandoned.
    pub fn on_reload_done(&mut self, label: &str, _now: u64) {
        if let Some(state) = self.labels.get_mut(label) {
            state.pending = false;
        }
    }

    pub fn on_failure(&mut self, label: &str, kind: FailureKind, now: u64) -> Action {
        if self.exit_begun || self.browser_gone {
            return Action::Ignore;
        }
        match kind {
            FailureKind::BrowserExited => {
                self.browser_gone = true;
                Action::BrowserExit
            }
            FailureKind::RendererExited => self.renderer_failed(label, now),
            FailureKind::RendererUnresponsive => self.renderer_unresponsive(label, now),
            FailureKind::FrameRendererExited
            | FailureKind::GpuExited
            | FailureKind::UtilityExited
            | FailureKind::SandboxHelperExited
            | FailureKind::Other(_) => Action::Ignore,
        }
    }

    fn renderer_failed(&mut self, label: &str, now: u64) -> Action {
        if is_snip_label(label) {
            Action::CancelSnip
        } else {
            self.reload(label, now)
        }
    }

    fn renderer_unresponsive(&mut self, label: &str, now: u64) -> Action {
        let state = self.state(label);
        if state.pending {
            return Action::Ignore;
        }
        state.unresponsive.push(now);
        state
            .unresponsive
            .retain(|at| age(now, *at) < UNRESPONSIVE_WINDOW_MS);
        if state.unresponsive.len() < UNRESPONSIVE_THRESHOLD {
            return Action::Ignore;
        }
        state.unresponsive.clear();
        self.renderer_failed(label, now)
    }

    fn reload(&mut self, label: &str, now: u64) -> Action {
        let state = self.state(label);
        if state.pending {
            return Action::Ignore;
        }
        if state.given_up {
            if age(now, state.last_failure) < RELOAD_WINDOW_MS {
                // Still failing: the quiet period restarts from this failure.
                state.last_failure = now;
                return Action::Ignore;
            }
            state.given_up = false;
            state.reloads.clear();
        }
        state.reloads.retain(|at| age(now, *at) < RELOAD_WINDOW_MS);
        let Some(&delay_ms) = RELOAD_DELAYS_MS.get(state.reloads.len()) else {
            state.given_up = true;
            state.last_failure = now;
            return Action::Ignore;
        };
        state.reloads.push(now);
        state.pending = true;
        state.last_failure = now;
        Action::Reload { delay_ms }
    }

    /// State for `label`, creating it. Memory stays bounded: a full table first evicts the label whose last
    /// failure is oldest (preferring one with no reload in flight).
    fn state(&mut self, label: &str) -> &mut LabelState {
        if !self.labels.contains_key(label) && self.labels.len() >= MAX_TRACKED_LABELS {
            let victim = self
                .labels
                .iter()
                .min_by_key(|(_, state)| (state.pending, state.last_failure))
                .map(|(name, _)| name.clone());
            if let Some(victim) = victim {
                self.labels.remove(&victim);
            }
        }
        self.labels.entry(label.to_owned()).or_default()
    }
}
