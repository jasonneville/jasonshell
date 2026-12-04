//! Opt-in secondary-monitor task strips (PRD-25 / WIN-23), behind the shell setting `ui.secondaryMonitorBars`.
//!
//! - [`plan`]: pure planner, label grammar, fullscreen targets, minimized-window monitor assignment, exit order.
//! - [`exec`]: the registry + executor over the [`exec::SecondaryBarOps`] seam (fake-tested).
//! - `ops` (Windows): the real Win32 side effects. ABM only; never the system work area, never Explorer's own
//!   secondary taskbars (monitors that still show one are skipped).
//!
//! The lifecycle worker drives [`reconcile`] after every relayout (display, DPI, work area, resume, `ABN_POSCHANGED`
//! of any bar), after an Explorer restart ([`note_explorer_restarted`], then a reconcile that re-registers every strip
//! that lost its registration) and after a committed settings save. Strips are only created once the primary shell's
//! activation has committed, and a strip failure never touches the primary bars; a failing device backs off
//! (1 s / 5 s / 30 s, then gives up until the monitor set or the setting changes, or Explorer restarts).

pub mod exec;
pub mod plan;

#[cfg(windows)]
pub(crate) mod ops;

pub use plan::is_secondary_bar_label;

#[cfg(windows)]
mod runtime {
    use super::exec::SecondaryBars;
    use super::ops::{self, Win32Ops};
    use super::plan::{
        secondary_fullscreen_targets, BarVisibility, FullscreenEntry, PlannerMonitor,
    };
    use crate::sync_ext::LockExt;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use tauri::AppHandle;

    static BARS: OnceLock<SecondaryBars<Win32Ops>> = OnceLock::new();
    /// Strips the fullscreen guard hid (so it only ever re-shows what it hid itself).
    static HIDDEN_FOR_FULLSCREEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

    pub(super) fn bars() -> Option<&'static SecondaryBars<Win32Ops>> {
        BARS.get()
    }

    /// Consecutive reconciles skipped because the primary runtime lock was busy; each re-posts a request until
    /// this bound, after which the next relayout or settings save reconciles anyway.
    static BUSY_RETRIES: AtomicU32 = AtomicU32::new(0);
    const MAX_BUSY_RETRIES: u32 = 5;

    pub(super) fn install(app: &AppHandle) {
        let _ = BARS.set(SecondaryBars::with_backoff(
            Win32Ops::new(app.clone()),
            &super::exec::BACKOFF_SCHEDULE,
        ));
    }

    fn enabled(app: &AppHandle) -> bool {
        crate::settings::cached_shell_settings(app)
            .is_ok_and(|settings| settings.ui.secondary_monitor_bars)
    }

    fn planner_monitors() -> Vec<PlannerMonitor> {
        let explorer_strips = crate::explorer::secondary_taskbar_monitor_rects();
        ops::enumerate_monitors()
            .into_iter()
            .map(|monitor| PlannerMonitor {
                has_explorer_taskbar: explorer_strips.contains(&ops::to_rect(monitor.bounds)),
                device: monitor.device,
                bounds: monitor.bounds,
                scale_factor: monitor.scale_factor,
                is_primary: monitor.is_primary,
            })
            .collect()
    }

    /// Lifecycle worker only (never the UI thread: a create waits for the UI thread to build the window).
    pub(super) fn reconcile(app: &AppHandle) -> Vec<String> {
        let Some(bars) = bars() else {
            return Vec::new();
        };
        let enabled = enabled(app);
        if !enabled && bars.current().is_empty() {
            // Setting off and nothing live: no enumeration, no OS work at all. Switching it on later starts fresh.
            bars.reset_backoff();
            return Vec::new();
        }
        if crate::graceful_exit::is_exit_accepted(app) {
            return Vec::new();
        }
        let committed = match crate::appbar::lifecycle_ops::committed_bottom_logical(app) {
            Ok(committed) => {
                BUSY_RETRIES.store(0, Ordering::Relaxed);
                committed
            }
            Err(()) => {
                // A resize holds the primary runtime lock: ask again shortly (bounded) instead of dropping it.
                if BUSY_RETRIES.fetch_add(1, Ordering::Relaxed) < MAX_BUSY_RETRIES {
                    crate::shell_lifecycle::request_secondary_reconcile();
                }
                return Vec::new();
            }
        };
        let Some(bottom_logical) = committed.or((!enabled).then_some(0.0)) else {
            // Secondary strips are created only after the primary activation has committed.
            return Vec::new();
        };
        let failed = bars.reconcile(enabled, &planner_monitors(), bottom_logical);
        // A device now backing off is retried when its wait ends, even if no other event arrives.
        if let Some(at) = bars.next_retry_at() {
            crate::shell_lifecycle::request_secondary_reconcile_at(at);
        }
        if !failed.is_empty() {
            tracing::warn!(failed = ?failed, "secondary bars: some strips could not be created or moved");
        }
        failed
    }

    pub(super) fn sync_fullscreen(foreground_device: impl FnOnce() -> Option<String>) {
        let Some(bars) = bars() else {
            return;
        };
        let live = bars.live_entries();
        if live.is_empty() {
            HIDDEN_FOR_FULLSCREEN.lock_or_recover().clear();
            return;
        }
        let device = foreground_device();
        let entries: Vec<FullscreenEntry> = live
            .iter()
            .map(|(label, device, _)| FullscreenEntry {
                label: label.clone(),
                device: device.clone(),
            })
            .collect();
        let mut hidden = HIDDEN_FOR_FULLSCREEN.lock_or_recover();
        hidden.retain(|label| live.iter().any(|(live_label, _, _)| live_label == label));
        for (label, visibility) in secondary_fullscreen_targets(device.as_deref(), &entries) {
            let Some((_, _, hwnd)) = live.iter().find(|(live_label, _, _)| *live_label == label)
            else {
                continue;
            };
            match visibility {
                BarVisibility::Hidden => {
                    if ops::set_strip_hidden(*hwnd, true) {
                        hidden.insert(label);
                    }
                }
                BarVisibility::Shown => {
                    if hidden.remove(&label) {
                        ops::set_strip_hidden(*hwnd, false);
                    }
                }
            }
        }
    }
}

/// Creates the (empty) registry. Called once from setup, before the lifecycle worker starts.
#[cfg(windows)]
pub(crate) fn install(app: &tauri::AppHandle) {
    runtime::install(app);
}

/// A well-formed `secondary-bar-<n>` label that the registry created (reserved before its window was built) and has
/// not torn down. Independent of the ABM registration, so an Explorer restart never cuts a strip off its feed. The
/// ACL glob `secondary-bar-*` cannot encode the grammar or liveness, so IPC policy and the state-feed hub check this.
pub fn is_live(label: &str) -> bool {
    #[cfg(windows)]
    {
        is_secondary_bar_label(label) && runtime::bars().is_some_and(|bars| bars.owns(label))
    }
    #[cfg(not(windows))]
    {
        let _ = label;
        false
    }
}

/// Plans and applies the strips for the current monitors and setting. Lifecycle worker only.
#[cfg(windows)]
pub(crate) fn reconcile(app: &tauri::AppHandle) -> Vec<String> {
    runtime::reconcile(app)
}

/// Explorer restarted (`TaskbarCreated`): every strip's ABM registration is stale and every failure backoff resets.
/// Marks them first (no OS work); the next enabled [`reconcile`] re-registers each strip.
#[cfg(windows)]
pub(crate) fn note_explorer_restarted() {
    if let Some(bars) = runtime::bars() {
        bars.mark_all_unregistered();
    }
}

/// Exit, after the primary shell was restored: removes every strip's reservation, then destroys its window.
pub(crate) fn shutdown() {
    #[cfg(windows)]
    if let Some(bars) = runtime::bars() {
        bars.shutdown();
    }
}

/// Fullscreen guard tick: hides only the strip on the monitor whose foreground app is fullscreen (`SW_HIDE`), and
/// re-shows (`SW_SHOWNOACTIVATE`) what it hid once that ends. `foreground_device` runs only when a strip is live.
#[cfg(windows)]
pub(crate) fn sync_fullscreen(foreground_device: impl FnOnce() -> Option<String>) {
    runtime::sync_fullscreen(foreground_device);
}
