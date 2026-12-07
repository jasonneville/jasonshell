//! Idle prewarm policy contract for the lazy windows. Included by path like `lazy_windows_policy.rs`
//! (`policy.rs` is std-only).
//!
//! Contract (RED until implemented):
//! * `PREWARM_LABELS = ["stack-popup", "command-panel", "task-preview", "task-gallery"]` (H3), `PREWARM_DELAY_MS = 4_000`, `PREWARM_STAGGER_MS = 1_500`.
//! * Every prewarm label is lazy, none is idle-torn-down (a prewarmed window is kept alive), no duplicates.
#[path = "../src/lazy_windows/policy.rs"]
mod policy;

use policy::*;
use std::collections::BTreeSet;

#[test]
fn prewarm_set_is_exactly_the_stack_popup_and_quick_commands() {
    let labels: BTreeSet<&str> = PREWARM_LABELS.iter().copied().collect();
    assert_eq!(
        labels,
        BTreeSet::from([
            "stack-popup",
            "command-panel",
            "task-preview",
            "task-gallery"
        ])
    );
    assert_eq!(PREWARM_LABELS.len(), labels.len(), "no duplicates");
}

#[test]
fn h3_hover_surfaces_are_prewarmed_and_exempt_from_idle_teardown() {
    for label in ["task-preview", "task-gallery"] {
        assert!(PREWARM_LABELS.contains(&label), "{label} must be prewarmed");
        assert!(
            !IDLE_TEARDOWN_LABELS.contains(&label),
            "{label} must not be idle-torn-down"
        );
        assert!(!is_stateless(label), "{label}");
    }
}

#[test]
fn h3_prewarm_and_idle_teardown_sets_are_disjoint_subsets_of_lazy() {
    for label in PREWARM_LABELS {
        assert!(!IDLE_TEARDOWN_LABELS.contains(label), "{label}");
    }
    for label in IDLE_TEARDOWN_LABELS {
        assert!(LAZY_LABELS.contains(label), "{label}");
    }
}

#[test]
fn prewarm_timing_is_a_delayed_staggered_start() {
    assert_eq!(PREWARM_DELAY_MS, 4_000);
    assert_eq!(PREWARM_STAGGER_MS, 1_500);
}

#[test]
fn every_prewarm_label_is_lazy_and_none_is_torn_down_when_idle() {
    for label in PREWARM_LABELS {
        assert!(LAZY_LABELS.contains(label), "{label} must be lazy");
        assert!(!EAGER_LABELS.contains(label), "{label} must not be eager");
        assert!(
            !IDLE_TEARDOWN_LABELS.contains(label),
            "{label}: a prewarmed window must never be torn down"
        );
        assert!(!is_stateless(label), "{label}");
    }
}

#[test]
fn a_hidden_prewarmed_window_is_never_idle_due_however_long_it_waits() {
    let mut reg: Registry<String> = Registry::new(Config::DEFAULT);
    for label in PREWARM_LABELS {
        let EnsureStep::Create { instance } = reg.ensure(label, 0) else {
            panic!("{label} should need creation");
        };
        assert!(reg.created(label, instance, 0));
        assert!(matches!(
            reg.ready(label, instance, 1),
            ReadyStep::Ready { pending: None }
        ));
        let query = reg.query(label);
        assert!(query.exists && query.ready && !query.visible, "{label}");
    }
    assert!(reg.idle_due(IDLE_TEARDOWN_MS * 1_000).is_empty());
    for label in PREWARM_LABELS {
        let instance = reg.query(label).instance.expect("instance");
        assert!(!reg.begin_teardown(label, instance, IDLE_TEARDOWN_MS * 1_000));
    }
}
