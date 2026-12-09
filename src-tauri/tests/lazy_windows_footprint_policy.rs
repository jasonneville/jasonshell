//! Footprint policy of the lazy windows (included by path like `lazy_windows_policy.rs`; `policy.rs` is
//! std-only).
//!
//! Contract:
//! * nothing is prewarmed: no prewarm constant or scheduler exists, a window is built only when something
//!   opens (or `prepare`s) it;
//! * the overlays that used to be eager (`context-menu-overlay`, `speech-indicator`,
//!   `quick-command-notification`) and the hover surfaces that used to be prewarmed (`task-preview`,
//!   `task-gallery`) plus `network-card` are lazy AND idle-torn-down, because Rust replays everything they
//!   show on each open;
//! * `stack-popup` and `command-panel` stay kept-alive: their renderer holds a dirty editor, an embedded
//!   terminal, an unsaved command draft or a pending input prompt that dies with the window.
#[path = "../src/lazy_windows/policy.rs"]
mod policy;

use policy::*;
use std::collections::BTreeSet;

/// Eager before the footprint work, now created on first use and destroyed when idle.
const NEWLY_LAZY: [&str; 3] = [
    "context-menu-overlay",
    "speech-indicator",
    "quick-command-notification",
];
/// Hover surfaces: prewarmed before, now built on the first hover and destroyed when idle.
const FORMERLY_PREWARMED_STATELESS: [&str; 2] = ["task-preview", "task-gallery"];
/// Prewarmed before and still kept alive, because the renderer owns state.
const FORMERLY_PREWARMED_STATEFUL: [&str; 2] = ["stack-popup", "command-panel"];

fn registry() -> Registry<String> {
    Registry::new(Config::DEFAULT)
}

fn boot(reg: &mut Registry<String>, label: &str) -> InstanceId {
    let EnsureStep::Create { instance } = reg.ensure(label, 0) else {
        panic!("{label} should need creation");
    };
    assert!(reg.created(label, instance, 0));
    assert!(matches!(
        reg.ready(label, instance, 1),
        ReadyStep::Ready { pending: None }
    ));
    instance
}

#[test]
fn no_prewarm_mechanism_remains_in_the_policy() {
    let source = include_str!("../src/lazy_windows/policy.rs");
    for gone in ["PREWARM_LABELS", "PREWARM_DELAY_MS", "PREWARM_STAGGER_MS"] {
        assert!(!source.contains(gone), "{gone} must not come back");
    }
    let glue = include_str!("../src/lazy_windows.rs");
    for gone in ["fn prewarm", "fn schedule_prewarm"] {
        assert!(!glue.contains(gone), "{gone} must not come back");
    }
    let main = include_str!("../src/main.rs");
    assert!(!main.contains("schedule_prewarm"));
}

#[test]
fn only_the_bars_and_search_are_eager() {
    let eager: BTreeSet<&str> = EAGER_LABELS.iter().copied().collect();
    assert_eq!(
        eager,
        BTreeSet::from(["top-bar", "bottom-bar", "search-panel"])
    );
    for label in NEWLY_LAZY {
        assert!(!EAGER_LABELS.contains(&label), "{label} is no longer eager");
        assert!(LAZY_LABELS.contains(&label), "{label} is lazy");
    }
}

#[test]
fn newly_lazy_overlays_and_hover_surfaces_are_idle_torn_down() {
    for label in NEWLY_LAZY
        .into_iter()
        .chain(FORMERLY_PREWARMED_STATELESS)
        .chain(["network-card"])
    {
        assert!(LAZY_LABELS.contains(&label), "{label}");
        assert!(IDLE_TEARDOWN_LABELS.contains(&label), "{label}");
        assert!(is_stateless(label), "{label}");
    }
}

/// Its tab lives in Rust and its rows, filter and sort reset on every open; the telemetry veto
/// (`process_manager::telemetry_active`) is the only guard it needs.
#[test]
fn process_manager_is_idle_torn_down_but_settings_is_not() {
    assert!(IDLE_TEARDOWN_LABELS.contains(&"process-manager"));
    assert!(is_stateless("process-manager"));
    assert!(
        !IDLE_TEARDOWN_LABELS.contains(&"settings-panel"),
        "unsaved shortcut and theme drafts live only in the renderer"
    );
}

#[test]
fn surfaces_whose_renderer_owns_state_are_not_torn_down() {
    for label in FORMERLY_PREWARMED_STATEFUL
        .into_iter()
        .chain(["terminal-panel", "settings-panel"])
    {
        assert!(LAZY_LABELS.contains(&label), "{label}");
        assert!(!IDLE_TEARDOWN_LABELS.contains(&label), "{label}");
        assert!(!is_stateless(label), "{label}");
    }
}

#[test]
fn teardown_labels_are_lazy_unique_and_never_eager() {
    let unique: BTreeSet<&str> = IDLE_TEARDOWN_LABELS.iter().copied().collect();
    assert_eq!(unique.len(), IDLE_TEARDOWN_LABELS.len(), "no duplicates");
    let lazy: BTreeSet<&str> = LAZY_LABELS.iter().copied().collect();
    assert_eq!(lazy.len(), LAZY_LABELS.len(), "no duplicates");
    for label in IDLE_TEARDOWN_LABELS {
        assert!(lazy.contains(label), "{label}");
        assert!(!EAGER_LABELS.contains(label), "{label}");
    }
}

#[test]
fn nothing_exists_until_something_opens_it() {
    let reg = registry();
    for label in LAZY_LABELS {
        let query = reg.query(label);
        assert!(!query.exists && !query.visible, "{label}");
    }
    assert!(reg.idle_due(u64::MAX).is_empty(), "nothing to tear down");
    assert_eq!(
        reg.next_deadline(),
        None,
        "the timer has no work at startup"
    );
}

#[test]
fn a_hidden_newly_stateless_window_is_due_after_the_threshold_and_rebuilt_as_a_new_instance() {
    for label in NEWLY_LAZY
        .into_iter()
        .chain(FORMERLY_PREWARMED_STATELESS)
        .chain(["network-card"])
    {
        let mut reg = registry();
        // Created at 0: hidden since creation, so due at exactly the threshold and not a tick before.
        let instance = boot(&mut reg, label);
        assert!(reg.idle_due(IDLE_TEARDOWN_MS - 1).is_empty(), "{label}");
        assert_eq!(
            reg.idle_due(IDLE_TEARDOWN_MS),
            vec![(label_static(label), instance)],
            "{label}"
        );
    }
}

#[test]
fn a_shown_window_is_never_due_and_a_hide_restarts_the_clock() {
    for label in NEWLY_LAZY
        .into_iter()
        .chain(FORMERLY_PREWARMED_STATELESS)
        .chain(["network-card"])
    {
        let mut reg = registry();
        let instance = boot(&mut reg, label);
        assert!(
            matches!(reg.open(label, "show".into(), 10), OpenStep::Deliver { .. }),
            "{label}"
        );
        assert!(reg.query(label).visible, "{label}");
        assert!(
            reg.idle_due(u64::MAX).is_empty(),
            "{label}: a window with open intent is never idle"
        );
        reg.hide(label, 100);
        assert!(
            reg.idle_due(100 + IDLE_TEARDOWN_MS - 1).is_empty(),
            "{label}"
        );
        assert_eq!(
            reg.idle_due(100 + IDLE_TEARDOWN_MS),
            vec![(label_static(label), instance)],
            "{label}"
        );
        assert!(
            reg.begin_teardown(label, instance, 100 + IDLE_TEARDOWN_MS),
            "{label}"
        );
        assert!(reg.destroyed(label, instance), "{label}");
        let EnsureStep::Create { instance: rebuilt } = reg.ensure(label, 100 + IDLE_TEARDOWN_MS)
        else {
            panic!("{label} is absent after teardown and is created again");
        };
        assert!(rebuilt > instance, "{label}: a new instance, never reused");
    }
}

#[test]
fn a_stateful_prewarm_survivor_is_never_due_however_long_it_stays_hidden() {
    let mut reg = registry();
    for label in FORMERLY_PREWARMED_STATEFUL {
        boot(&mut reg, label);
    }
    assert!(reg.idle_due(IDLE_TEARDOWN_MS * 1_000).is_empty());
    for label in FORMERLY_PREWARMED_STATEFUL {
        let instance = reg.query(label).instance.expect("instance");
        assert!(!reg.begin_teardown(label, instance, IDLE_TEARDOWN_MS * 1_000));
        assert!(!reg.begin_rebuild(label, instance), "{label}");
    }
}

fn label_static(label: &str) -> &'static str {
    LAZY_LABELS
        .iter()
        .copied()
        .find(|known| *known == label)
        .expect("a lazy label")
}

/// `shell_teardown_blocked` needs a real `Wry` app, so its arms are pinned at the source: every label that
/// owns something that dies with its window must keep its veto.
#[test]
fn the_shell_teardown_vetoes_cover_every_window_that_owns_live_state() {
    let glue = include_str!("../src/lazy_windows.rs");
    let from = glue
        .find("fn shell_teardown_blocked")
        .expect("shell_teardown_blocked");
    let body = &glue[from..glue[from..]
        .find("#[cfg(test)]")
        .map_or(glue.len(), |n| from + n)];
    for (label, veto) in [
        ("TASK_PREVIEW_LABEL", "has_live_thumbnail"),
        ("TASK_GALLERY_LABEL", "task_gallery::is_open"),
        ("QUICK_LAUNCH_PANEL_LABEL", "session_active"),
        ("QUICK_COMMAND_NOTIFICATION_LABEL", "has_pending_banner"),
        ("PROCESS_MANAGER_LABEL", "telemetry_active"),
    ] {
        let arm = body
            .find(&format!("{label} =>"))
            .unwrap_or_else(|| panic!("{label} has a veto arm"));
        assert!(
            body[arm..].lines().take(4).any(|line| line.contains(veto)),
            "{label} is vetoed by {veto}"
        );
    }
}
