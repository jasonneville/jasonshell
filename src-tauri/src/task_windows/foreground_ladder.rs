//! Std-only policy for taskbar window activation (no Win32 types so it is unit-testable):
//! the foreground ladder, outcome counters, the post-activation lookup order and the
//! restore-wait pacing. `actions::activate_window` drives it with real Win32 ops.
//!
//! Foreground-lock choice: the click that triggers an activation is delivered to this process,
//! which is what grants it the right to call `SetForegroundWindow`, so the first attempt needs no
//! help. Synthetic ALT injection is deliberately NOT used: it would interact with the Windows-key
//! hook. `AttachThreadInput` (rung 1) and `SwitchToThisWindow` (rung 2) are the only escalations.

use std::time::Duration;

/// Operations the ladder needs; the real impl wraps Win32 calls on one target window.
pub trait ForegroundOps {
    /// BringWindowToTop(target). Not part of the "single SetForegroundWindow" budget.
    fn bring_to_top(&mut self);
    /// One SetForegroundWindow(target); returns its BOOL result.
    fn set_foreground(&mut self) -> bool;
    /// GetForegroundWindow() is the target or its root owner.
    fn is_target_foreground(&mut self) -> bool;
    /// Fallback rung 1: AttachThreadInput + BringWindowToTop + SetForegroundWindow (released by a guard).
    fn attach_and_retry(&mut self);
    /// Fallback rung 2: SwitchToThisWindow.
    fn switch_to_this_window(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForegroundOutcome {
    Ok,
    Fallback,
    Failed,
}

/// Ok: first attempt left the target foreground. Fallback: needed a fallback rung and the target
/// ended up foreground. Failed: still not foreground after the whole ladder.
pub fn run_foreground_ladder(ops: &mut impl ForegroundOps) -> ForegroundOutcome {
    ops.bring_to_top();
    let _ = ops.set_foreground();
    if ops.is_target_foreground() {
        return ForegroundOutcome::Ok;
    }
    ops.attach_and_retry();
    if ops.is_target_foreground() {
        return ForegroundOutcome::Fallback;
    }
    ops.switch_to_this_window();
    if ops.is_target_foreground() {
        ForegroundOutcome::Fallback
    } else {
        ForegroundOutcome::Failed
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ActivationOutcomeCounters {
    pub ok: u64,
    pub fallback: u64,
    pub failed: u64,
}

impl ActivationOutcomeCounters {
    pub fn record(&mut self, outcome: ForegroundOutcome) {
        let slot = match outcome {
            ForegroundOutcome::Ok => &mut self.ok,
            ForegroundOutcome::Fallback => &mut self.fallback,
            ForegroundOutcome::Failed => &mut self.failed,
        };
        *slot = slot.saturating_add(1);
    }
}

/// Process-path lookup runs AFTER activation, and only when activation succeeded.
pub fn activate_then_lookup<R>(
    activate: impl FnOnce() -> Result<(), String>,
    lookup: impl FnOnce() -> Option<R>,
) -> Result<Option<R>, String> {
    activate()?;
    Ok(lookup())
}

pub const RESTORE_POLL_INTERVAL_MS: u64 = 15;
pub const RESTORE_WAIT_CAP_MS: u64 = 500;

/// Polls `is_restored` first, then sleeps `RESTORE_POLL_INTERVAL_MS` between polls until restored or
/// the summed sleeps reach about `RESTORE_WAIT_CAP_MS`. Returns whether the window restored.
pub fn wait_for_restore(
    mut is_restored: impl FnMut() -> bool,
    mut sleep: impl FnMut(Duration),
) -> bool {
    let mut slept = 0;
    loop {
        if is_restored() {
            return true;
        }
        if slept + RESTORE_POLL_INTERVAL_MS > RESTORE_WAIT_CAP_MS {
            return false;
        }
        sleep(Duration::from_millis(RESTORE_POLL_INTERVAL_MS));
        slept += RESTORE_POLL_INTERVAL_MS;
    }
}
