//! Pure planner for the opt-in secondary-monitor task strips (PRD-25 / WIN-23).
//!
//! `std` + `crate::layout` only (no OS, no Tauri), so `tests/secondary_bars_plan.rs` includes this file by path.
//! It turns "which monitors exist" plus "which strips are live" into an ordered list of [`Action`]s:
//! every `Destroy` first (frees ABM reservations and cap slots), then every `Move`, then every `Create`.
//! Bars are matched to monitors by device name (`MONITORINFOEXW::szDevice`), never by enumeration order, and
//! matching geometry plans nothing at all, so an ABM echo (`ABN_POSCHANGED` after our own `ABM_SETPOS`) can never
//! turn into a reservation loop.

use crate::layout::{
    plan_monitor_shell_layout, MonitorDescriptor, MonitorId, MonitorShellOwnership, Rect,
};

/// Most secondary strips the shell ever runs at once.
pub const MAX_SECONDARY_BARS: usize = 6;

const LABEL_PREFIX: &str = "secondary-bar-";

/// `^secondary-bar-[1-9][0-9]{0,5}$`, ASCII digits only.
pub fn is_secondary_bar_label(label: &str) -> bool {
    let Some(digits) = label.strip_prefix(LABEL_PREFIX) else {
        return false;
    };
    let bytes = digits.as_bytes();
    (1..=6).contains(&bytes.len()) && bytes[0] != b'0' && bytes.iter().all(u8::is_ascii_digit)
}

/// `secondary-bar-<id>`. The caller owns the monotonic counter; ids are never reused.
pub fn secondary_bar_label(id: u32) -> String {
    format!("{LABEL_PREFIX}{id}")
}

/// The numeric id of a well-formed label.
pub fn secondary_bar_id(label: &str) -> Option<u32> {
    if !is_secondary_bar_label(label) {
        return None;
    }
    label[LABEL_PREFIX.len()..].parse().ok()
}

/// One display as the planner sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannerMonitor {
    /// `MONITORINFOEXW::szDevice`, e.g. `\\.\DISPLAY2`.
    pub device: String,
    /// Physical monitor bounds in virtual-desktop coordinates.
    pub bounds: Rect,
    pub scale_factor: f64,
    pub is_primary: bool,
    /// Explorer still runs its own secondary taskbar (`Shell_SecondaryTrayWnd`) on this monitor.
    pub has_explorer_taskbar: bool,
}

/// One live (or being-created) strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentBar {
    pub label: String,
    pub device: String,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Create {
        label: String,
        device: String,
        rect: Rect,
    },
    Move {
        label: String,
        rect: Rect,
    },
    Destroy {
        label: String,
    },
}

/// The bottom strip each secondary monitor should carry, in monitor order. Disabled, primary (or the stand-in
/// primary when nothing is flagged) and monitors that still have Explorer's own secondary taskbar get none.
fn desired_strips(
    enabled: bool,
    monitors: &[PlannerMonitor],
    bottom_logical: f64,
) -> Vec<(&str, Rect)> {
    if !enabled {
        return Vec::new();
    }
    let descriptors: Vec<MonitorDescriptor> = monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| MonitorDescriptor {
            id: MonitorId(index as u32),
            bounds: monitor.bounds,
            scale_factor: monitor.scale_factor,
            is_primary: monitor.is_primary,
        })
        .collect();
    plan_monitor_shell_layout(&descriptors, 0.0, bottom_logical)
        .into_iter()
        .zip(monitors)
        .filter(|(plan, monitor)| {
            plan.ownership == MonitorShellOwnership::SecondaryTaskStrip
                && !monitor.is_primary
                && !monitor.has_explorer_taskbar
        })
        .map(|(plan, monitor)| (monitor.device.as_str(), plan.bottom_strip))
        .collect()
}

/// Destroy -> Move -> Create. `Create` labels are `secondary-bar-<next_id>`, `<next_id + 1>`, ... in monitor order,
/// capped at [`MAX_SECONDARY_BARS`] live strips counted after this plan's destroys.
pub fn plan_secondary_bars(
    enabled: bool,
    monitors: &[PlannerMonitor],
    current: &[CurrentBar],
    bottom_logical: f64,
    next_id: u32,
) -> Vec<Action> {
    let desired = desired_strips(enabled, monitors, bottom_logical);
    let mut destroys = Vec::new();
    let mut moves = Vec::new();
    let mut claimed: Vec<&str> = Vec::new();

    for bar in current {
        let wanted = desired.iter().find(|(device, _)| *device == bar.device);
        match wanted {
            // A second bar for the same device (never planned, but never trusted either) is destroyed.
            Some((device, rect)) if !claimed.contains(device) => {
                claimed.push(device);
                if *rect != bar.rect {
                    moves.push(Action::Move {
                        label: bar.label.clone(),
                        rect: *rect,
                    });
                }
            }
            _ => destroys.push(Action::Destroy {
                label: bar.label.clone(),
            }),
        }
    }

    let kept = current.len() - destroys.len();
    let slots = MAX_SECONDARY_BARS.saturating_sub(kept);
    let mut id = next_id;
    let creates: Vec<Action> = desired
        .iter()
        .filter(|(device, _)| !claimed.contains(device))
        .take(slots)
        .map(|(device, rect)| {
            let label = secondary_bar_label(id);
            id = id.saturating_add(1);
            Action::Create {
                label,
                device: (*device).to_owned(),
                rect: *rect,
            }
        })
        .collect();

    destroys.into_iter().chain(moves).chain(creates).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarVisibility {
    Shown,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenEntry {
    pub label: String,
    pub device: String,
}

/// The visibility every strip should have while `fullscreen_device` (if any) runs a fullscreen app: only the strip
/// on that monitor hides. Empty input, empty output.
pub fn secondary_fullscreen_targets(
    fullscreen_device: Option<&str>,
    entries: &[FullscreenEntry],
) -> Vec<(String, BarVisibility)> {
    entries
        .iter()
        .map(|entry| {
            let visibility = if fullscreen_device == Some(entry.device.as_str()) {
                BarVisibility::Hidden
            } else {
                BarVisibility::Shown
            };
            (entry.label.clone(), visibility)
        })
        .collect()
}

fn overlap_area(a: Rect, b: Rect) -> i64 {
    let width = i64::from(a.right.min(b.right)) - i64::from(a.left.max(b.left));
    let height = i64::from(a.bottom.min(b.bottom)) - i64::from(a.top.max(b.top));
    if width > 0 && height > 0 {
        width * height
    } else {
        0
    }
}

fn gap_distance_squared(a: Rect, b: Rect) -> i64 {
    let dx = (i64::from(b.left) - i64::from(a.right))
        .max(i64::from(a.left) - i64::from(b.right))
        .max(0);
    let dy = (i64::from(b.top) - i64::from(a.bottom))
        .max(i64::from(a.top) - i64::from(b.bottom))
        .max(0);
    dx * dx + dy * dy
}

/// The device of the monitor a (minimized window's restore) rect belongs to: largest overlap, ties to the first
/// monitor; no overlap snaps to the nearest monitor (ties first); no monitors gives `""`.
pub fn monitor_key_for_rect(rect: Rect, monitors: &[(String, Rect)]) -> String {
    let mut best: Option<(&str, i64)> = None;
    for (device, bounds) in monitors {
        let area = overlap_area(rect, *bounds);
        if area > 0 && best.is_none_or(|(_, top)| area > top) {
            best = Some((device, area));
        }
    }
    if let Some((device, _)) = best {
        return device.to_owned();
    }
    let mut nearest: Option<(&str, i64)> = None;
    for (device, bounds) in monitors {
        let distance = gap_distance_squared(rect, *bounds);
        if nearest.is_none_or(|(_, closest)| distance < closest) {
            nearest = Some((device, distance));
        }
    }
    nearest
        .map(|(device, _)| device.to_owned())
        .unwrap_or_default()
}

/// [`monitor_key_for_rect`] for a minimized window's `WINDOWPLACEMENT::rcNormalPosition`, which is in workspace
/// coordinates (offset by the work area of its monitor, e.g. a top AppBar). The rect is shifted by that monitor's
/// `rcWork - rcMonitor` origin offset before assignment. `monitors` is `(device, monitor rect, work rect)`.
pub fn monitor_key_for_workspace_rect(rect: Rect, monitors: &[(String, Rect, Rect)]) -> String {
    let bounds: Vec<(String, Rect)> = monitors
        .iter()
        .map(|(device, monitor, _)| (device.clone(), *monitor))
        .collect();
    let first_guess = monitor_key_for_rect(rect, &bounds);
    let Some((_, monitor, work)) = monitors
        .iter()
        .find(|(device, _, _)| *device == first_guess)
    else {
        return first_guess;
    };
    let (dx, dy) = (work.left - monitor.left, work.top - monitor.top);
    let screen = Rect {
        left: rect.left.saturating_add(dx),
        top: rect.top.saturating_add(dy),
        right: rect.right.saturating_add(dx),
        bottom: rect.bottom.saturating_add(dy),
    };
    monitor_key_for_rect(screen, &bounds)
}

/// Exit order for the strips: the primary shell is restored first, then every secondary ABM reservation is
/// removed, then the secondary windows are destroyed.
/// (`appbar::restore_on_shell_exit` + `SecondaryBars::shutdown` implement it; tests pin the order.)
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStep {
    RestorePrimary,
    RemoveSecondaryReservations,
    DestroySecondaryWindows,
}

#[allow(dead_code)]
pub fn exit_steps() -> Vec<ExitStep> {
    vec![
        ExitStep::RestorePrimary,
        ExitStep::RemoveSecondaryReservations,
        ExitStep::DestroySecondaryWindows,
    ]
}
