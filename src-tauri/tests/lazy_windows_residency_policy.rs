//! Residency policy of the lazy windows: when a hidden window's WebView2 controller goes invisible and its
//! memory target drops to LOW, and what an open must restore first (included by path; `policy.rs` is std-only).
//!
//! Contract:
//! * only lazy windows are ever staged: the bars and the search panel are not in the registry at all, so their
//!   controllers are never touched (the blank-on-hide defect of `fullscreen-blank-scout.md`);
//! * `terminal-panel`, `stack-popup`, `command-panel`, `quick-command-notification` and `speech-indicator`
//!   are never made invisible (hidden renderers there keep running);
//! * the two overlays that must paint at once stay at the NORMAL memory target;
//! * a step is due only for a ready, hidden window with no open waiting, exactly at its delay, once;
//! * an open takes the restore record (visible first, memory second) and a second open finds nothing to undo.
#[path = "../src/lazy_windows/policy.rs"]
mod policy;

use policy::*;
use std::collections::BTreeSet;

fn registry() -> Registry<String> {
    Registry::new(Config::DEFAULT)
}

fn boot(reg: &mut Registry<String>, label: &str, at: Millis) -> InstanceId {
    let EnsureStep::Create { instance } = reg.ensure(label, at) else {
        panic!("{label} should need creation");
    };
    assert!(reg.created(label, instance, at));
    assert!(matches!(
        reg.ready(label, instance, at),
        ReadyStep::Ready { pending: None }
    ));
    instance
}

fn label_static(label: &str) -> &'static str {
    LAZY_LABELS
        .iter()
        .copied()
        .find(|known| *known == label)
        .expect("a lazy label")
}

#[test]
fn the_delays_are_the_documented_constants() {
    assert_eq!(HIDDEN_LOW_MEMORY_MS, 60_000);
    assert_eq!(HIDDEN_INVISIBLE_MS, 2_000);
    assert_eq!(Config::DEFAULT.low_memory_ms, HIDDEN_LOW_MEMORY_MS);
    assert_eq!(Config::DEFAULT.invisible_ms, HIDDEN_INVISIBLE_MS);
    assert!(HIDDEN_INVISIBLE_MS < HIDDEN_LOW_MEMORY_MS);
    assert!(HIDDEN_LOW_MEMORY_MS < IDLE_TEARDOWN_MS);
}

#[test]
fn staged_sets_are_lazy_unique_and_never_the_bars_or_search() {
    for set in [INVISIBLE_LABELS, LOW_MEMORY_LABELS] {
        let unique: BTreeSet<&str> = set.iter().copied().collect();
        assert_eq!(unique.len(), set.len(), "no duplicates");
        for label in set {
            assert!(LAZY_LABELS.contains(label), "{label} is lazy");
            assert!(!EAGER_LABELS.contains(label), "{label} is not eager");
        }
    }
    for eager in EAGER_LABELS {
        assert!(!hides_controller(eager), "{eager}");
        assert!(!lowers_memory(eager), "{eager}");
    }
}

#[test]
fn windows_that_keep_running_hidden_are_never_made_invisible() {
    for label in [
        "terminal-panel",
        "stack-popup",
        "command-panel",
        "quick-command-notification",
        "speech-indicator",
    ] {
        assert!(LAZY_LABELS.contains(&label), "{label}");
        assert!(!hides_controller(label), "{label} keeps running hidden");
    }
    for label in ["quick-command-notification", "speech-indicator"] {
        assert!(!lowers_memory(label), "{label} must paint at once");
    }
    for label in ["terminal-panel", "stack-popup", "command-panel"] {
        assert!(lowers_memory(label), "{label} only trims its caches");
    }
}

#[test]
fn every_other_lazy_window_is_staged() {
    let invisible: BTreeSet<&str> = INVISIBLE_LABELS.iter().copied().collect();
    let skipped: BTreeSet<&str> = [
        "terminal-panel",
        "stack-popup",
        "command-panel",
        "quick-command-notification",
        "speech-indicator",
    ]
    .into_iter()
    .collect();
    let lazy: BTreeSet<&str> = LAZY_LABELS.iter().copied().collect();
    let expected: BTreeSet<&str> = lazy.difference(&skipped).copied().collect();
    assert_eq!(invisible, expected);
}

#[test]
fn a_hidden_ready_window_is_staged_exactly_at_each_delay_and_once() {
    let mut reg = registry();
    let audio = boot(&mut reg, "audio-panel", 10);
    assert!(reg.stage_due(10 + HIDDEN_INVISIBLE_MS - 1).is_empty());
    assert_eq!(reg.next_stage_deadline(), Some(10 + HIDDEN_INVISIBLE_MS));
    assert_eq!(
        reg.stage_due(10 + HIDDEN_INVISIBLE_MS),
        vec![("audio-panel", audio, Stage::Invisible)]
    );
    assert!(!reg.begin_stage(
        "audio-panel",
        audio,
        Stage::Invisible,
        10 + HIDDEN_INVISIBLE_MS - 1
    ));
    assert!(reg.begin_stage(
        "audio-panel",
        audio,
        Stage::Invisible,
        10 + HIDDEN_INVISIBLE_MS
    ));
    assert!(
        !reg.begin_stage(
            "audio-panel",
            audio,
            Stage::Invisible,
            10 + HIDDEN_INVISIBLE_MS
        ),
        "applied once"
    );
    assert!(reg.stage_due(10 + HIDDEN_LOW_MEMORY_MS - 1).is_empty());
    assert_eq!(reg.next_stage_deadline(), Some(10 + HIDDEN_LOW_MEMORY_MS));
    assert_eq!(
        reg.stage_due(10 + HIDDEN_LOW_MEMORY_MS),
        vec![("audio-panel", audio, Stage::LowMemory)]
    );
    assert!(reg.begin_stage(
        "audio-panel",
        audio,
        Stage::LowMemory,
        10 + HIDDEN_LOW_MEMORY_MS
    ));
    assert_eq!(reg.next_stage_deadline(), None, "nothing left to stage");
    assert!(reg.stage_due(u64::MAX).is_empty());
}

#[test]
fn a_window_that_stays_running_hidden_only_ever_gets_low_memory() {
    for label in ["terminal-panel", "stack-popup", "command-panel"] {
        let mut reg = registry();
        let instance = boot(&mut reg, label, 0);
        assert!(reg.stage_due(HIDDEN_INVISIBLE_MS).is_empty(), "{label}");
        assert!(
            !reg.begin_stage(label, instance, Stage::Invisible, u64::MAX),
            "{label} is never invisible"
        );
        assert_eq!(
            reg.stage_due(HIDDEN_LOW_MEMORY_MS),
            vec![(label_static(label), instance, Stage::LowMemory)],
            "{label}"
        );
    }
}

#[test]
fn the_always_ready_overlays_are_never_staged() {
    for label in ["quick-command-notification", "speech-indicator"] {
        let mut reg = registry();
        let instance = boot(&mut reg, label, 0);
        assert!(reg.stage_due(u64::MAX).is_empty(), "{label}");
        assert!(!reg.begin_stage(label, instance, Stage::Invisible, u64::MAX));
        assert!(!reg.begin_stage(label, instance, Stage::LowMemory, u64::MAX));
    }
}

#[test]
fn only_a_hidden_ready_window_with_nothing_waiting_is_a_candidate() {
    let mut reg = registry();
    // Created but its renderer has not reported: not staged.
    let EnsureStep::Create { instance } = reg.ensure("audio-panel", 0) else {
        panic!("create");
    };
    assert!(reg.created("audio-panel", instance, 0));
    assert!(reg.stage_due(u64::MAX).is_empty(), "awaiting ready");
    assert_eq!(reg.next_stage_deadline(), None);
    assert!(matches!(
        reg.ready("audio-panel", instance, 1),
        ReadyStep::Ready { pending: None }
    ));
    // Visible intent: never staged.
    assert!(matches!(
        reg.open("audio-panel", "show".into(), 5),
        OpenStep::Deliver { .. }
    ));
    assert!(reg.stage_due(u64::MAX).is_empty(), "open window");
    assert!(!reg.begin_stage("audio-panel", instance, Stage::Invisible, u64::MAX));
    // A hide restarts both clocks from the hide.
    reg.hide("audio-panel", 100);
    assert!(reg.stage_due(100 + HIDDEN_INVISIBLE_MS - 1).is_empty());
    assert_eq!(reg.stage_due(100 + HIDDEN_INVISIBLE_MS).len(), 1);
    // A stale instance and an unknown label are refused.
    assert!(!reg.begin_stage("audio-panel", instance + 1, Stage::Invisible, u64::MAX));
    assert!(!reg.begin_stage("nope", instance, Stage::Invisible, u64::MAX));
    assert!(!reg.begin_stage("top-bar", instance, Stage::Invisible, u64::MAX));
    assert_eq!(reg.take_restore("top-bar"), Restore::default());
}

#[test]
fn an_open_takes_the_restore_record_once_and_a_destroy_clears_it() {
    let mut reg = registry();
    let audio = boot(&mut reg, "audio-panel", 0);
    assert!(reg.begin_stage("audio-panel", audio, Stage::Invisible, HIDDEN_INVISIBLE_MS));
    assert!(reg.begin_stage("audio-panel", audio, Stage::LowMemory, HIDDEN_LOW_MEMORY_MS));
    assert!(matches!(
        reg.open("audio-panel", "show".into(), HIDDEN_LOW_MEMORY_MS + 1),
        OpenStep::Deliver { .. }
    ));
    let restore = reg.take_restore("audio-panel");
    assert_eq!(
        restore,
        Restore {
            visible: true,
            memory: true
        }
    );
    assert!(!restore.is_empty());
    assert!(reg.take_restore("audio-panel").is_empty(), "restored once");

    // Hidden again: staged again from the new hide.
    reg.hide("audio-panel", 200_000);
    assert_eq!(reg.stage_due(200_000 + HIDDEN_INVISIBLE_MS).len(), 1);

    // A destroyed window leaves nothing for its successor.
    assert!(reg.begin_stage(
        "audio-panel",
        audio,
        Stage::Invisible,
        200_000 + HIDDEN_INVISIBLE_MS
    ));
    assert!(reg.destroyed("audio-panel", audio));
    assert!(reg.take_restore("audio-panel").is_empty());
    assert!(reg.stage_due(u64::MAX).is_empty(), "an absent window");
}

#[test]
fn staging_never_changes_the_idle_teardown_clock() {
    let mut reg = registry();
    let audio = boot(&mut reg, "audio-panel", 0);
    assert!(reg.begin_stage("audio-panel", audio, Stage::Invisible, HIDDEN_INVISIBLE_MS));
    assert!(reg.begin_stage("audio-panel", audio, Stage::LowMemory, HIDDEN_LOW_MEMORY_MS));
    assert_eq!(reg.next_deadline(), Some(IDLE_TEARDOWN_MS));
    assert!(reg.idle_due(IDLE_TEARDOWN_MS - 1).is_empty());
    assert_eq!(reg.idle_due(IDLE_TEARDOWN_MS), vec![("audio-panel", audio)]);
}

#[test]
fn a_veto_touch_pushes_every_unapplied_step_back() {
    let mut reg = registry();
    let audio = boot(&mut reg, "audio-panel", 0);
    reg.touch("audio-panel", 1_000);
    assert!(reg.stage_due(1_000 + HIDDEN_INVISIBLE_MS - 1).is_empty());
    assert_eq!(
        reg.stage_due(1_000 + HIDDEN_INVISIBLE_MS),
        vec![("audio-panel", audio, Stage::Invisible)]
    );
}
