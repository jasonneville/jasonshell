//! Tier 3 item 6: pure closing-motion state machine (RED until `src/surface_hide/policy.rs` exists).
//!
//! Included by path like `lazy_windows_policy.rs`: `policy.rs` must be `std`-only (no `crate::`, tauri,
//! windows, clock or threads). See item6-contract.md section H for the API this file pins.
#![allow(dead_code)]

#[path = "../src/surface_hide/policy.rs"]
mod policy;

use policy::*;
use std::collections::BTreeSet;

const AUDIO: &str = "audio-panel";
const SEARCH: &str = "search-panel";
const SETTINGS: &str = "settings-panel";

fn visible() -> Ctx {
    Ctx {
        visible: true,
        motion_allowed: true,
    }
}

fn closing(step: HideStep) -> (Nonce, Millis) {
    match step {
        HideStep::Closing { nonce, deadline } => (nonce, deadline),
        other => panic!("expected Closing, got {other:?}"),
    }
}

#[test]
fn constants_match_the_product_decision() {
    assert_eq!(EXIT_MOTION_MAX_MS, 140);
    assert_eq!(ACK_TIMEOUT_MS, 180);
    assert!(EXIT_MOTION_MAX_MS < ACK_TIMEOUT_MS);
}

#[test]
fn participants_and_never_lists_are_disjoint_and_pinned() {
    let participants: BTreeSet<_> = PARTICIPANTS.iter().copied().collect();
    let never: BTreeSet<_> = NEVER_ANIMATED.iter().copied().collect();
    assert!(participants.is_disjoint(&never));
    assert_eq!(
        participants,
        BTreeSet::from([
            "search-panel",
            "audio-panel",
            "calendar-panel",
            "notification-center",
            "island-panel",
            "tray-panel",
            "quick-launch-panel",
            "speech-history-panel",
            "command-panel",
            "settings-panel",
            "process-manager",
        ])
    );
    for label in [
        "top-bar",
        "bottom-bar",
        "context-menu-overlay",
        "speech-indicator",
        "task-gallery",
        "task-preview",
        "stack-popup",
        "terminal-panel",
        "network-card",
    ] {
        assert!(never.contains(label), "{label} must never animate its hide");
    }
}

#[test]
fn only_dismissals_are_animated() {
    let animated: Vec<_> = Reason::ALL
        .iter()
        .copied()
        .filter(|r| r.is_animated())
        .collect();
    assert_eq!(
        animated,
        vec![
            Reason::Escape,
            Reason::CloseButton,
            Reason::ToggleOff,
            Reason::FocusLoss
        ]
    );
    for reason in [
        Reason::SnippingCapture,
        Reason::SessionLock,
        Reason::Relayout,
        Reason::Activation,
        Reason::SynchronousContract,
    ] {
        assert!(Reason::ALL.contains(&reason));
        assert!(!reason.is_animated(), "{reason:?} needs a synchronous hide");
    }
}

#[test]
fn immediate_reasons_hide_now_and_never_spend_a_nonce() {
    let mut machine = Machine::new();
    for reason in Reason::ALL.iter().copied().filter(|r| !r.is_animated()) {
        assert_eq!(
            machine.request(AUDIO, reason, 0, visible()),
            HideStep::HideNow
        );
        assert!(!machine.is_closing(AUDIO));
    }
    let (nonce, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    assert_eq!(nonce, 1, "immediate requests allocate no nonce");
}

#[test]
fn non_participants_and_unknown_labels_always_hide_now() {
    let mut machine = Machine::new();
    for label in NEVER_ANIMATED.iter().copied().chain(["not-a-window", ""]) {
        assert_eq!(
            machine.request(label, Reason::Escape, 0, visible()),
            HideStep::HideNow,
            "{label}"
        );
    }
}

#[test]
fn motion_disallowed_hides_now() {
    let mut machine = Machine::new();
    let ctx = Ctx {
        visible: true,
        motion_allowed: false,
    };
    assert_eq!(
        machine.request(AUDIO, Reason::Escape, 0, ctx),
        HideStep::HideNow
    );
}

#[test]
fn an_already_hidden_window_has_nothing_to_do() {
    let mut machine = Machine::new();
    let ctx = Ctx {
        visible: false,
        motion_allowed: true,
    };
    assert_eq!(
        machine.request(AUDIO, Reason::Escape, 0, ctx),
        HideStep::Hidden
    );
    assert!(!machine.is_closing(AUDIO));
}

#[test]
fn animated_request_closes_with_a_180ms_deadline() {
    let mut machine = Machine::new();
    let (nonce, deadline) = closing(machine.request(AUDIO, Reason::Escape, 1_000, visible()));
    assert_eq!(nonce, 1);
    assert_eq!(deadline, 1_180);
    assert!(machine.is_closing(AUDIO));
    assert_eq!(machine.next_deadline(), Some(1_180));
}

#[test]
fn a_second_request_joins_the_closing_without_extending_the_deadline() {
    let mut machine = Machine::new();
    let (nonce, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    assert_eq!(
        machine.request(AUDIO, Reason::FocusLoss, 100, visible()),
        HideStep::AlreadyClosing { nonce }
    );
    assert_eq!(machine.next_deadline(), Some(180));
}

#[test]
fn ack_with_the_current_nonce_commits_exactly_once() {
    let mut machine = Machine::new();
    let (nonce, _) = closing(machine.request(AUDIO, Reason::CloseButton, 0, visible()));
    assert_eq!(machine.ack(AUDIO, nonce + 1), AckStep::Stale);
    assert!(machine.is_closing(AUDIO), "a wrong nonce changes nothing");
    assert_eq!(
        machine.ack(SETTINGS, nonce),
        AckStep::Stale,
        "nonce belongs to another label"
    );
    assert_eq!(machine.ack(AUDIO, nonce), AckStep::Commit);
    assert_eq!(machine.ack(AUDIO, nonce), AckStep::Stale);
    assert!(!machine.is_closing(AUDIO));
    assert_eq!(machine.next_deadline(), None);
}

#[test]
fn ack_for_unknown_label_is_stale_not_a_panic() {
    let mut machine = Machine::new();
    assert_eq!(machine.ack("not-a-window", 1), AckStep::Stale);
    assert_eq!(machine.ack(AUDIO, 0), AckStep::Stale);
    assert_eq!(machine.ack(AUDIO, u64::MAX), AckStep::Stale);
}

#[test]
fn timeout_commits_at_the_deadline_and_not_before() {
    let mut machine = Machine::new();
    let (nonce, _) = closing(machine.request(AUDIO, Reason::Escape, 50, visible()));
    assert!(machine.expire(50 + ACK_TIMEOUT_MS - 1).is_empty());
    assert_eq!(
        machine.expire(50 + ACK_TIMEOUT_MS),
        vec![Expired {
            label: AUDIO,
            nonce
        }]
    );
    assert!(
        machine.expire(10_000).is_empty(),
        "each closing expires once"
    );
    assert_eq!(
        machine.ack(AUDIO, nonce),
        AckStep::Stale,
        "a late ack cannot hide again"
    );
}

#[test]
fn expire_reports_every_due_label_in_one_call() {
    let mut machine = Machine::new();
    let (a, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    let (b, _) = closing(machine.request(SEARCH, Reason::Escape, 10, visible()));
    let (c, _) = closing(machine.request(SETTINGS, Reason::Escape, 500, visible()));
    let mut due = machine.expire(190);
    due.sort_by_key(|e| e.nonce);
    assert_eq!(
        due,
        vec![
            Expired {
                label: AUDIO,
                nonce: a
            },
            Expired {
                label: SEARCH,
                nonce: b
            }
        ]
    );
    assert!(machine.is_closing(SETTINGS));
    assert_ne!(b, c);
}

#[test]
fn a_newer_show_or_focus_cancels_the_closing() {
    let mut machine = Machine::new();
    let (nonce, _) = closing(machine.request(AUDIO, Reason::FocusLoss, 0, visible()));
    assert_eq!(machine.cancel(AUDIO), Some(nonce));
    assert!(!machine.is_closing(AUDIO));
    assert_eq!(
        machine.ack(AUDIO, nonce),
        AckStep::Stale,
        "the cancelled nonce can no longer hide"
    );
    assert!(
        machine.expire(10_000).is_empty(),
        "a cancelled closing never times out into a hide"
    );
    assert_eq!(machine.cancel(AUDIO), None, "nothing left to cancel");
    assert_eq!(machine.next_deadline(), None);
}

#[test]
fn cancel_only_touches_its_own_label() {
    let mut machine = Machine::new();
    let (a, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    let (b, _) = closing(machine.request(SEARCH, Reason::Escape, 0, visible()));
    assert_eq!(machine.cancel(AUDIO), Some(a));
    assert!(machine.is_closing(SEARCH));
    assert_eq!(machine.ack(SEARCH, b), AckStep::Commit);
}

#[test]
fn a_request_after_cancel_gets_a_fresh_nonce() {
    let mut machine = Machine::new();
    let (first, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    machine.cancel(AUDIO);
    let (second, _) = closing(machine.request(AUDIO, Reason::Escape, 10, visible()));
    assert!(second > first);
    assert_eq!(machine.ack(AUDIO, first), AckStep::Stale);
    assert_eq!(machine.ack(AUDIO, second), AckStep::Commit);
}

#[test]
fn an_immediate_reason_retires_a_closing() {
    let mut machine = Machine::new();
    let (nonce, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    assert_eq!(
        machine.request(AUDIO, Reason::SessionLock, 20, visible()),
        HideStep::HideNow
    );
    assert!(!machine.is_closing(AUDIO));
    assert_eq!(machine.ack(AUDIO, nonce), AckStep::Stale);
    assert!(machine.expire(10_000).is_empty());
}

#[test]
fn nonces_are_nonzero_unique_and_increasing_across_labels() {
    let mut machine = Machine::new();
    let mut seen = BTreeSet::new();
    let mut last = 0;
    for round in 0..4u64 {
        for label in PARTICIPANTS {
            let (nonce, _) =
                closing(machine.request(label, Reason::Escape, round * 1_000, visible()));
            assert!(nonce > 0 && nonce > last);
            assert!(seen.insert(nonce));
            last = nonce;
            machine.ack(label, nonce);
        }
    }
}

#[test]
fn graceful_exit_commits_pending_closings_and_refuses_new_motion() {
    let mut machine = Machine::new();
    let (a, _) = closing(machine.request(AUDIO, Reason::Escape, 0, visible()));
    let (b, _) = closing(machine.request(SEARCH, Reason::Escape, 0, visible()));
    let mut pending = machine.begin_exit();
    pending.sort_by_key(|e| e.nonce);
    assert_eq!(
        pending,
        vec![
            Expired {
                label: AUDIO,
                nonce: a
            },
            Expired {
                label: SEARCH,
                nonce: b
            }
        ]
    );
    assert_eq!(machine.next_deadline(), None);
    assert_eq!(
        machine.request(SETTINGS, Reason::Escape, 1, visible()),
        HideStep::HideNow
    );
    assert!(machine.begin_exit().is_empty(), "idempotent");
}

#[test]
fn a_hostile_clock_never_panics() {
    let mut machine = Machine::new();
    let step = machine.request(AUDIO, Reason::Escape, u64::MAX, visible());
    assert!(matches!(step, HideStep::Closing { .. } | HideStep::HideNow));
    let _ = machine.expire(0);
    let _ = machine.expire(u64::MAX);
}

#[test]
fn shown_is_announced_only_for_a_real_hidden_to_shown_change_of_a_participant() {
    for label in PARTICIPANTS {
        assert!(
            should_announce_shown(label, false),
            "{label}: hidden -> shown"
        );
        assert!(
            !should_announce_shown(label, true),
            "{label}: re-show of a visible window"
        );
    }
    for label in NEVER_ANIMATED.iter().copied().chain(["not-a-window", ""]) {
        assert!(
            !should_announce_shown(label, false),
            "{label}: never participates"
        );
    }
}

#[test]
fn the_reason_set_is_exactly_the_nine_pinned_ones() {
    assert_eq!(
        Reason::ALL,
        &[
            Reason::Escape,
            Reason::CloseButton,
            Reason::ToggleOff,
            Reason::FocusLoss,
            Reason::SnippingCapture,
            Reason::SessionLock,
            Reason::Relayout,
            Reason::Activation,
            Reason::SynchronousContract,
        ]
    );
}
