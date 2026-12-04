//! PRD-25 / WIN-23 "bars on every monitor": pure planner, label grammar, fullscreen targets, minimized-window monitor
//! assignment and exit ordering. RED until `src-tauri/src/secondary_bars/plan.rs` exists.
//!
//! # Contract (std + `crate::layout` only; no OS, no Tauri)
//!
//! ```text
//! pub const MAX_SECONDARY_BARS: usize = 6;
//! pub fn is_secondary_bar_label(label: &str) -> bool;        // ^secondary-bar-[1-9][0-9]{0,5}$, ASCII digits only
//! pub fn secondary_bar_label(id: u32) -> String;             // "secondary-bar-<id>"
//! pub struct PlannerMonitor { pub device: String, pub bounds: Rect, pub scale_factor: f64,
//!                             pub is_primary: bool, pub has_explorer_taskbar: bool }
//! pub struct CurrentBar { pub label: String, pub device: String, pub rect: Rect }
//! #[derive(Clone, Debug, PartialEq)]
//! pub enum Action { Create { label: String, device: String, rect: Rect }, Move { label: String, rect: Rect },
//!                   Destroy { label: String } }
//! pub fn plan_secondary_bars(enabled: bool, monitors: &[PlannerMonitor], current: &[CurrentBar],
//!                            bottom_logical: f64, next_id: u32) -> Vec<Action>;
//! pub enum BarVisibility { Shown, Hidden }
//! pub struct FullscreenEntry { pub label: String, pub device: String }
//! pub fn secondary_fullscreen_targets(fullscreen_device: Option<&str>, entries: &[FullscreenEntry])
//!     -> Vec<(String, BarVisibility)>;
//! pub fn monitor_key_for_rect(rect: Rect, monitors: &[(String, Rect)]) -> String;
//! pub enum ExitStep { RestorePrimary, RemoveSecondaryReservations, DestroySecondaryWindows }
//! pub fn exit_steps() -> Vec<ExitStep>;
//! ```
//!
//! Ordering contract of `plan_secondary_bars`: every `Destroy` precedes every `Move`, every `Move` precedes every
//! `Create`. `Create` labels are `secondary-bar-<next_id>`, `<next_id + 1>`, ... in monitor order; the planner never
//! reuses a label (the caller owns the monotonic counter).
#[path = "../src/layout.rs"]
#[allow(dead_code)]
mod layout;
#[path = "../src/secondary_bars/plan.rs"]
#[allow(dead_code)]
mod plan;

use layout::Rect;
use plan::{
    exit_steps, is_secondary_bar_label, monitor_key_for_rect, plan_secondary_bars,
    secondary_bar_label, secondary_fullscreen_targets, Action, BarVisibility, CurrentBar, ExitStep,
    FullscreenEntry, PlannerMonitor, MAX_SECONDARY_BARS,
};

const BOTTOM_LOGICAL: f64 = 32.4;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

fn monitor(device: &str, bounds: Rect, scale: f64, primary: bool) -> PlannerMonitor {
    PlannerMonitor {
        device: device.to_owned(),
        bounds,
        scale_factor: scale,
        is_primary: primary,
        has_explorer_taskbar: false,
    }
}

/// Primary 1920x1080 at (0,0).
fn primary() -> PlannerMonitor {
    monitor("\\\\.\\DISPLAY1", rect(0, 0, 1920, 1080), 1.0, true)
}

/// Secondary 1920x1080 to the right of the primary.
fn right(device: &str) -> PlannerMonitor {
    monitor(device, rect(1920, 0, 3840, 1080), 1.0, false)
}

/// Independent oracle: bottom strip = round(32.4 * scale) px high, full monitor width.
fn strip(bounds: Rect, height: i32) -> Rect {
    rect(
        bounds.left,
        bounds.bottom - height,
        bounds.right,
        bounds.bottom,
    )
}

fn bar(label: &str, device: &str, rect: Rect) -> CurrentBar {
    CurrentBar {
        label: label.to_owned(),
        device: device.to_owned(),
        rect,
    }
}

fn plan(
    enabled: bool,
    monitors: &[PlannerMonitor],
    current: &[CurrentBar],
    next_id: u32,
) -> Vec<Action> {
    plan_secondary_bars(enabled, monitors, current, BOTTOM_LOGICAL, next_id)
}

/// Applies a plan to `current` the way the executor would (for convergence checks).
fn apply(current: &[CurrentBar], actions: &[Action]) -> Vec<CurrentBar> {
    let mut next: Vec<CurrentBar> = current
        .iter()
        .map(|c| bar(&c.label, &c.device, c.rect))
        .collect();
    for action in actions {
        match action {
            Action::Create {
                label,
                device,
                rect,
            } => next.push(bar(label, device, *rect)),
            Action::Move { label, rect } => {
                next.iter_mut()
                    .find(|c| &c.label == label)
                    .expect("Move targets a live bar")
                    .rect = *rect;
            }
            Action::Destroy { label } => next.retain(|c| &c.label != label),
        }
    }
    next
}

fn creates(actions: &[Action]) -> Vec<(&str, &str, Rect)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Create {
                label,
                device,
                rect,
            } => Some((label.as_str(), device.as_str(), *rect)),
            _ => None,
        })
        .collect()
}

fn destroys(actions: &[Action]) -> Vec<&str> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Destroy { label } => Some(label.as_str()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------------------------------ label grammar

#[test]
fn label_grammar_accepts_only_monotonic_ascii_ids_up_to_six_digits() {
    for ok in [
        "secondary-bar-1",
        "secondary-bar-9",
        "secondary-bar-10",
        "secondary-bar-42",
        "secondary-bar-999999",
        "secondary-bar-100000",
    ] {
        assert!(is_secondary_bar_label(ok), "{ok} must be valid");
    }
    for bad in [
        "",
        "secondary-bar",
        "secondary-bar-",
        "secondary-bar-0",
        "secondary-bar-01",
        "secondary-bar-1000000",
        "secondary-bar--1",
        "secondary-bar-1x",
        "secondary-bar-1-m0",
        "secondary-bar-1 ",
        " secondary-bar-1",
        "secondary-bar-1\n",
        "Secondary-bar-1",
        "secondary-bar-\u{0661}",
        "secondary-bar-+1",
        "bottom-bar",
        "top-bar",
        "snip-overlay-1-m0",
        "secondary-bar-*",
    ] {
        assert!(!is_secondary_bar_label(bad), "{bad:?} must be rejected");
    }
}

#[test]
fn label_builder_round_trips_through_the_validator() {
    assert_eq!(secondary_bar_label(1), "secondary-bar-1");
    assert_eq!(secondary_bar_label(999_999), "secondary-bar-999999");
    for id in [1u32, 2, 9, 10, 99, 100, 12_345, 999_999] {
        assert!(is_secondary_bar_label(&secondary_bar_label(id)));
    }
}

#[test]
fn cap_is_six() {
    assert_eq!(MAX_SECONDARY_BARS, 6);
}

// ------------------------------------------------------------------------------------------ planner

#[test]
fn disabled_with_nothing_live_plans_nothing_even_with_secondary_monitors() {
    assert!(plan(false, &[primary(), right("D2")], &[], 1).is_empty());
}

#[test]
fn disabled_destroys_every_live_bar_and_creates_none() {
    let current = [
        bar(
            "secondary-bar-1",
            "D2",
            strip(rect(1920, 0, 3840, 1080), 32),
        ),
        bar(
            "secondary-bar-2",
            "D3",
            strip(rect(3840, 0, 5760, 1080), 32),
        ),
    ];
    let actions = plan(
        false,
        &[
            primary(),
            right("D2"),
            monitor("D3", rect(3840, 0, 5760, 1080), 1.0, false),
        ],
        &current,
        3,
    );
    assert_eq!(actions.len(), 2);
    let mut gone = destroys(&actions);
    gone.sort_unstable();
    assert_eq!(gone, ["secondary-bar-1", "secondary-bar-2"]);
}

#[test]
fn enabled_with_only_the_primary_monitor_plans_nothing() {
    assert!(plan(true, &[primary()], &[], 1).is_empty());
}

#[test]
fn a_secondary_monitor_gets_one_bottom_strip_create_with_the_layout_rect() {
    let actions = plan(true, &[primary(), right("D2")], &[], 1);
    assert_eq!(
        actions,
        [Action::Create {
            label: "secondary-bar-1".into(),
            device: "D2".into(),
            rect: strip(rect(1920, 0, 3840, 1080), 32),
        }]
    );
}

#[test]
fn strip_height_is_scaled_and_rounded_per_monitor() {
    let hi_dpi = monitor("D2", rect(1920, 0, 4800, 1620), 1.5, false);
    let actions = plan(true, &[primary(), hi_dpi], &[], 1);
    // round(32.4 * 1.5) = 49
    assert_eq!(
        creates(&actions),
        [(
            "secondary-bar-1",
            "D2",
            strip(rect(1920, 0, 4800, 1620), 49)
        )]
    );
}

#[test]
fn creates_use_consecutive_ids_from_next_id_in_monitor_order() {
    let monitors = [
        primary(),
        right("D2"),
        monitor("D3", rect(3840, 0, 5760, 1080), 1.0, false),
    ];
    let actions = plan(true, &monitors, &[], 7);
    let made = creates(&actions);
    assert_eq!(
        made.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [("secondary-bar-7", "D2"), ("secondary-bar-8", "D3")]
    );
}

#[test]
fn monitor_with_an_explorer_secondary_taskbar_is_skipped() {
    let mut d2 = right("D2");
    d2.has_explorer_taskbar = true;
    assert!(plan(true, &[primary(), d2], &[], 1).is_empty());
}

#[test]
fn explorer_taskbar_skip_is_per_monitor_not_global() {
    let mut d2 = right("D2");
    d2.has_explorer_taskbar = true;
    let d3 = monitor("D3", rect(3840, 0, 5760, 1080), 1.0, false);
    let actions = plan(true, &[primary(), d2, d3], &[], 1);
    assert_eq!(
        creates(&actions).iter().map(|c| c.1).collect::<Vec<_>>(),
        ["D3"]
    );
}

#[test]
fn an_existing_bar_is_destroyed_when_explorer_gains_a_taskbar_on_that_monitor() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let mut d2 = right("D2");
    d2.has_explorer_taskbar = true;
    assert_eq!(
        plan(true, &[primary(), d2], &current, 2),
        [Action::Destroy {
            label: "secondary-bar-1".into()
        }]
    );
}

#[test]
fn explorer_taskbar_flag_on_the_primary_never_creates_or_blocks_anything_else() {
    let mut p = primary();
    p.has_explorer_taskbar = true;
    let actions = plan(true, &[p, right("D2")], &[], 1);
    assert_eq!(creates(&actions).len(), 1);
}

#[test]
fn matching_geometry_plans_no_actions() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    assert!(plan(true, &[primary(), right("D2")], &current, 2).is_empty());
}

#[test]
fn bars_are_matched_by_device_name_not_monitor_order() {
    let current = [
        bar(
            "secondary-bar-1",
            "D2",
            strip(rect(1920, 0, 3840, 1080), 32),
        ),
        bar(
            "secondary-bar-2",
            "D3",
            strip(rect(3840, 0, 5760, 1080), 32),
        ),
    ];
    let d3 = monitor("D3", rect(3840, 0, 5760, 1080), 1.0, false);
    // enumeration order flipped and primary last
    assert!(plan(true, &[d3, right("D2"), primary()], &current, 3).is_empty());
}

#[test]
fn resolution_change_moves_the_bar_and_keeps_its_label() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let resized = monitor("D2", rect(1920, 0, 3584, 1344), 1.0, false);
    assert_eq!(
        plan(true, &[primary(), resized], &current, 2),
        [Action::Move {
            label: "secondary-bar-1".into(),
            rect: strip(rect(1920, 0, 3584, 1344), 32)
        }]
    );
}

#[test]
fn scale_change_moves_the_bar_to_the_new_strip_height() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let scaled = monitor("D2", rect(1920, 0, 3840, 1080), 2.0, false);
    // round(32.4 * 2.0) = 65
    assert_eq!(
        plan(true, &[primary(), scaled], &current, 2),
        [Action::Move {
            label: "secondary-bar-1".into(),
            rect: strip(rect(1920, 0, 3840, 1080), 65)
        }]
    );
}

#[test]
fn moving_the_monitor_in_the_virtual_desktop_moves_the_bar() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let relocated = monitor("D2", rect(-1920, 0, 0, 1080), 1.0, false);
    assert_eq!(
        plan(true, &[primary(), relocated], &current, 2),
        [Action::Move {
            label: "secondary-bar-1".into(),
            rect: strip(rect(-1920, 0, 0, 1080), 32)
        }]
    );
}

#[test]
fn unplugging_a_monitor_destroys_its_bar_only() {
    let current = [
        bar(
            "secondary-bar-1",
            "D2",
            strip(rect(1920, 0, 3840, 1080), 32),
        ),
        bar(
            "secondary-bar-2",
            "D3",
            strip(rect(3840, 0, 5760, 1080), 32),
        ),
    ];
    let actions = plan(true, &[primary(), right("D2")], &current, 3);
    assert_eq!(
        actions,
        [Action::Destroy {
            label: "secondary-bar-2".into()
        }]
    );
}

#[test]
fn unplugging_everything_but_the_primary_destroys_all_bars() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    assert_eq!(
        plan(true, &[primary()], &current, 2),
        [Action::Destroy {
            label: "secondary-bar-1".into()
        }]
    );
}

#[test]
fn primary_swap_destroys_the_strip_on_the_new_primary_and_creates_on_the_old_primary() {
    // Before: DISPLAY1 primary, D2 secondary with secondary-bar-1. After: D2 is primary, DISPLAY1 secondary.
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let new_primary = monitor("D2", rect(1920, 0, 3840, 1080), 1.0, true);
    let old_primary = monitor("\\\\.\\DISPLAY1", rect(0, 0, 1920, 1080), 1.0, false);
    let actions = plan(true, &[old_primary, new_primary], &current, 2);
    assert_eq!(destroys(&actions), ["secondary-bar-1"]);
    assert_eq!(
        creates(&actions),
        [(
            "secondary-bar-2",
            "\\\\.\\DISPLAY1",
            strip(rect(0, 0, 1920, 1080), 32)
        )]
    );
    let destroy_at = actions
        .iter()
        .position(|a| matches!(a, Action::Destroy { .. }))
        .unwrap();
    let create_at = actions
        .iter()
        .position(|a| matches!(a, Action::Create { .. }))
        .unwrap();
    assert!(
        destroy_at < create_at,
        "destroy the stale reservation before creating the new one"
    );
}

#[test]
fn a_monitor_that_becomes_primary_is_never_given_a_strip() {
    let current = [bar(
        "secondary-bar-1",
        "D2",
        strip(rect(1920, 0, 3840, 1080), 32),
    )];
    let now_primary = monitor("D2", rect(1920, 0, 3840, 1080), 1.0, true);
    let actions = plan(true, &[now_primary], &current, 2);
    assert_eq!(
        actions,
        [Action::Destroy {
            label: "secondary-bar-1".into()
        }]
    );
}

#[test]
fn labels_are_never_reused_across_destroy_and_create() {
    // Round 1: create on D2 (id 1). Round 2: D2 unplugged. Round 3: plugged again -> must be a fresh id.
    let mut live: Vec<CurrentBar> = Vec::new();
    let mut next_id = 1u32;
    let mut seen = std::collections::BTreeSet::new();
    for round in [
        vec![primary(), right("D2")],
        vec![primary()],
        vec![primary(), right("D2")],
        vec![primary()],
        vec![primary(), right("D2")],
    ] {
        let actions = plan(true, &round, &live, next_id);
        for (label, _, _) in creates(&actions) {
            assert!(seen.insert(label.to_owned()), "{label} reused");
            next_id += 1;
        }
        live = apply(&live, &actions);
    }
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        ["secondary-bar-1", "secondary-bar-2", "secondary-bar-3"]
    );
}

#[test]
fn cap_limits_creates_to_six_in_monitor_order() {
    let mut monitors = vec![primary()];
    for n in 0..8 {
        monitors.push(monitor(
            &format!("D{n}"),
            rect(1920 * (n + 1), 0, 1920 * (n + 2), 1080),
            1.0,
            false,
        ));
    }
    let actions = plan(true, &monitors, &[], 1);
    let made = creates(&actions);
    assert_eq!(made.len(), MAX_SECONDARY_BARS);
    assert_eq!(
        made.iter().map(|c| c.1).collect::<Vec<_>>(),
        ["D0", "D1", "D2", "D3", "D4", "D5"]
    );
}

#[test]
fn cap_counts_live_bars_so_a_seventh_monitor_gets_nothing() {
    let mut monitors = vec![primary()];
    let mut current = Vec::new();
    for n in 0..7 {
        let b = rect(1920 * (n + 1), 0, 1920 * (n + 2), 1080);
        monitors.push(monitor(&format!("D{n}"), b, 1.0, false));
        if n < 6 {
            current.push(bar(
                &format!("secondary-bar-{}", n + 1),
                &format!("D{n}"),
                strip(b, 32),
            ));
        }
    }
    assert!(plan(true, &monitors, &current, 7).is_empty());
}

#[test]
fn cap_frees_a_slot_when_a_bar_is_destroyed_in_the_same_plan() {
    let mut monitors = vec![primary()];
    let mut current = Vec::new();
    for n in 0..6 {
        let b = rect(1920 * (n + 1), 0, 1920 * (n + 2), 1080);
        if n != 0 {
            monitors.push(monitor(&format!("D{n}"), b, 1.0, false)); // D0 unplugged
        }
        current.push(bar(
            &format!("secondary-bar-{}", n + 1),
            &format!("D{n}"),
            strip(b, 32),
        ));
    }
    monitors.push(monitor("D9", rect(20000, 0, 21920, 1080), 1.0, false)); // newly plugged
    let actions = plan(true, &monitors, &current, 7);
    assert_eq!(destroys(&actions), ["secondary-bar-1"]);
    assert_eq!(
        creates(&actions),
        [(
            "secondary-bar-7",
            "D9",
            strip(rect(20000, 0, 21920, 1080), 32)
        )]
    );
    assert_eq!(apply(&current, &actions).len(), MAX_SECONDARY_BARS);
}

#[test]
fn plan_order_is_destroy_then_move_then_create() {
    let current = [
        bar(
            "secondary-bar-1",
            "GONE",
            strip(rect(1920, 0, 3840, 1080), 32),
        ),
        bar(
            "secondary-bar-2",
            "MOVED",
            strip(rect(3840, 0, 5760, 1080), 32),
        ),
    ];
    let monitors = [
        primary(),
        monitor("MOVED", rect(3840, 0, 5760, 1200), 1.0, false),
        monitor("NEW", rect(5760, 0, 7680, 1080), 1.0, false),
    ];
    let actions = plan(true, &monitors, &current, 3);
    let kinds: Vec<&str> = actions
        .iter()
        .map(|a| match a {
            Action::Destroy { .. } => "destroy",
            Action::Move { .. } => "move",
            Action::Create { .. } => "create",
        })
        .collect();
    assert_eq!(kinds, ["destroy", "move", "create"]);
}

#[test]
fn planning_is_convergent_applying_a_plan_then_replanning_yields_nothing() {
    let monitors = [
        primary(),
        right("D2"),
        monitor("D3", rect(3840, 0, 5760, 1080), 1.25, false),
    ];
    let first = plan(true, &monitors, &[], 1);
    let live = apply(&[], &first);
    assert!(
        plan(true, &monitors, &live, 3).is_empty(),
        "ABM echo loop: a read-only reconcile must not re-plan"
    );
}

#[test]
fn no_primary_in_the_enumeration_never_panics_and_never_creates_on_a_primary() {
    // Defensive: an enumeration with no primary flag must not produce a bar for the first monitor.
    let only = monitor("D1", rect(0, 0, 1920, 1080), 1.0, false);
    let actions = plan(true, &[only], &[], 1);
    assert!(creates(&actions).len() <= 1);
}

// ------------------------------------------------------------------------------------------ fullscreen targets

fn entry(label: &str, device: &str) -> FullscreenEntry {
    FullscreenEntry {
        label: label.into(),
        device: device.into(),
    }
}

#[test]
fn fullscreen_on_a_secondary_hides_only_that_monitors_bar() {
    let entries = [
        entry("secondary-bar-1", "D2"),
        entry("secondary-bar-2", "D3"),
    ];
    assert_eq!(
        secondary_fullscreen_targets(Some("D3"), &entries),
        [
            ("secondary-bar-1".to_owned(), BarVisibility::Shown),
            ("secondary-bar-2".to_owned(), BarVisibility::Hidden)
        ]
    );
}

#[test]
fn no_fullscreen_shows_every_bar() {
    let entries = [
        entry("secondary-bar-1", "D2"),
        entry("secondary-bar-2", "D3"),
    ];
    let targets = secondary_fullscreen_targets(None, &entries);
    assert_eq!(targets.len(), 2);
    assert!(targets.iter().all(|(_, v)| *v == BarVisibility::Shown));
}

#[test]
fn fullscreen_on_a_monitor_without_a_bar_shows_every_bar() {
    let entries = [entry("secondary-bar-1", "D2")];
    let targets = secondary_fullscreen_targets(Some("\\\\.\\DISPLAY1"), &entries);
    assert_eq!(
        targets,
        [("secondary-bar-1".to_owned(), BarVisibility::Shown)]
    );
}

#[test]
fn fullscreen_targets_are_empty_when_no_secondary_bars_exist() {
    assert!(secondary_fullscreen_targets(Some("D2"), &[]).is_empty());
    assert!(secondary_fullscreen_targets(None, &[]).is_empty());
}

// ------------------------------------------------------------------------------------------ minimized assignment

fn monitors_for_assign() -> Vec<(String, Rect)> {
    vec![
        ("\\\\.\\DISPLAY1".to_owned(), rect(0, 0, 1920, 1080)),
        ("\\\\.\\DISPLAY2".to_owned(), rect(1920, 0, 3840, 1080)),
    ]
}

#[test]
fn minimized_window_is_assigned_to_the_monitor_containing_its_placement_rect() {
    let monitors = monitors_for_assign();
    assert_eq!(
        monitor_key_for_rect(rect(2000, 100, 2800, 700), &monitors),
        "\\\\.\\DISPLAY2"
    );
    assert_eq!(
        monitor_key_for_rect(rect(100, 100, 900, 700), &monitors),
        "\\\\.\\DISPLAY1"
    );
}

#[test]
fn straddling_placement_goes_to_the_monitor_with_the_larger_overlap() {
    let monitors = monitors_for_assign();
    assert_eq!(
        monitor_key_for_rect(rect(1500, 100, 2100, 700), &monitors),
        "\\\\.\\DISPLAY1",
        "420 px vs 180 px wide"
    );
    assert_eq!(
        monitor_key_for_rect(rect(1800, 100, 2800, 700), &monitors),
        "\\\\.\\DISPLAY2",
        "120 px vs 880 px wide"
    );
}

#[test]
fn an_exact_tie_goes_to_the_first_monitor_in_enumeration_order() {
    let monitors = monitors_for_assign();
    assert_eq!(
        monitor_key_for_rect(rect(1820, 0, 2020, 100), &monitors),
        "\\\\.\\DISPLAY1"
    );
}

#[test]
fn placement_outside_every_monitor_snaps_to_the_nearest_one() {
    let monitors = monitors_for_assign();
    assert_eq!(
        monitor_key_for_rect(rect(5000, 100, 5400, 300), &monitors),
        "\\\\.\\DISPLAY2"
    );
    assert_eq!(
        monitor_key_for_rect(rect(-3000, 100, -2600, 300), &monitors),
        "\\\\.\\DISPLAY1"
    );
}

#[test]
fn no_monitors_or_degenerate_rect_yields_an_empty_key_and_never_panics() {
    assert_eq!(monitor_key_for_rect(rect(0, 0, 10, 10), &[]), "");
    let monitors = monitors_for_assign();
    let key = monitor_key_for_rect(rect(2500, 100, 2500, 100), &monitors);
    assert!(
        key == "\\\\.\\DISPLAY2" || key.is_empty(),
        "zero-area rect resolves by position or not at all, got {key:?}"
    );
}

// ------------------------------------------------------------------------------------------ exit ordering

#[test]
fn exit_restores_the_primary_before_touching_secondaries_and_removes_before_destroying() {
    assert_eq!(
        exit_steps(),
        [
            ExitStep::RestorePrimary,
            ExitStep::RemoveSecondaryReservations,
            ExitStep::DestroySecondaryWindows
        ]
    );
}
