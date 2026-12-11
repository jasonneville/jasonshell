//! Fix #3 (menu dismissal), contract item 2: the native backstop for DISMISS-01.
//!
//! The top bar is activatable, so pressing a launcher while its flyout is open blurs the flyout and native hides
//! it with `Reason::FocusLoss`; the launcher's click (mouseup) then arrives and asks to SHOW the same flyout
//! again. The closing-motion machine remembers, per label, the instant of the last `FocusLoss` dismissal and a
//! show requested within `REOPEN_REFUSAL_MS` of it is refused. Pure and `std`-only like the rest of `policy.rs`.
//!
//! Required API in `src/surface_hide/policy.rs` (this file is RED until it exists):
//!   * `pub const REOPEN_REFUSAL_MS: Millis = 300;`
//!   * `pub fn refuse_reopen(now: Millis, last_focus_loss_at: Option<Millis>) -> bool`
//!       true only when a `FocusLoss` instant exists and `now - last_focus_loss_at < REOPEN_REFUSAL_MS`
//!       (299 ms refuses, 300 ms allows; `None` allows).
//!   * `Machine::request(label, Reason::FocusLoss, now, ctx)` RECORDS `now` for `label` (any step it returns:
//!     `Closing`, `AlreadyClosing`, `HideNow` when motion is off) and every other reason leaves the record alone.
//!   * `Machine::refuse_show(&self, label: &str, now: Millis) -> bool` = `refuse_reopen(now, <that label's record>)`.
#![allow(dead_code)]

#[path = "../src/surface_hide/policy.rs"]
mod policy;

use policy::*;

const AUDIO: &str = "audio-panel";
const CALENDAR: &str = "calendar-panel";

fn visible() -> Ctx {
    Ctx {
        visible: true,
        motion_allowed: true,
    }
}

fn no_motion() -> Ctx {
    Ctx {
        visible: true,
        motion_allowed: false,
    }
}

#[test]
fn the_refusal_window_is_three_hundred_milliseconds() {
    assert_eq!(REOPEN_REFUSAL_MS, 300);
}

#[test]
fn refuse_reopen_boundaries() {
    assert!(!refuse_reopen(1_000, None), "never dismissed by blur");
    assert!(refuse_reopen(1_000, Some(1_000)), "same instant");
    assert!(refuse_reopen(1_299, Some(1_000)), "299 ms after");
    assert!(!refuse_reopen(1_300, Some(1_000)), "300 ms after is allowed");
    assert!(!refuse_reopen(9_000, Some(1_000)), "long after");
}

#[test]
fn a_focus_loss_dismissal_refuses_a_show_for_that_label_inside_the_window() {
    let mut machine = Machine::new();
    assert!(!machine.refuse_show(AUDIO, 0), "nothing recorded yet");
    machine.request(AUDIO, Reason::FocusLoss, 1_000, visible());
    assert!(machine.refuse_show(AUDIO, 1_000));
    assert!(machine.refuse_show(AUDIO, 1_299));
    assert!(!machine.refuse_show(AUDIO, 1_300));
    assert!(!machine.refuse_show(AUDIO, 5_000));
}

#[test]
fn the_record_is_per_label() {
    let mut machine = Machine::new();
    machine.request(AUDIO, Reason::FocusLoss, 1_000, visible());
    assert!(machine.refuse_show(AUDIO, 1_100));
    assert!(!machine.refuse_show(CALENDAR, 1_100), "another panel's blur does not block this one");
    assert!(!machine.refuse_show("not-a-panel", 1_100));
}

#[test]
fn only_focus_loss_records() {
    for reason in Reason::ALL.iter().copied().filter(|reason| *reason != Reason::FocusLoss) {
        let mut machine = Machine::new();
        machine.request(AUDIO, reason, 1_000, visible());
        assert!(
            !machine.refuse_show(AUDIO, 1_050),
            "{reason:?} is not a blur dismissal and must not refuse a reopen"
        );
    }
}

#[test]
fn a_focus_loss_is_recorded_even_when_the_exit_motion_is_off() {
    // Client-area animation off: the hide is immediate (HideNow) but the press race is the same.
    let mut machine = Machine::new();
    let step = machine.request(AUDIO, Reason::FocusLoss, 2_000, no_motion());
    assert_eq!(step, HideStep::HideNow);
    assert!(machine.refuse_show(AUDIO, 2_100));
}

#[test]
fn a_new_focus_loss_restarts_the_window() {
    let mut machine = Machine::new();
    machine.request(AUDIO, Reason::FocusLoss, 1_000, visible());
    assert!(!machine.refuse_show(AUDIO, 2_000));
    machine.request(AUDIO, Reason::FocusLoss, 3_000, visible());
    assert!(machine.refuse_show(AUDIO, 3_100));
    assert!(!machine.refuse_show(AUDIO, 3_300));
}

#[test]
fn non_participants_never_refuse() {
    // stack-popup, terminal-panel and the bars are not closing-motion participants: native keeps their toggles.
    let mut machine = Machine::new();
    for label in ["stack-popup", "terminal-panel", "top-bar", "task-gallery"] {
        machine.request(label, Reason::FocusLoss, 1_000, visible());
        assert!(!machine.refuse_show(label, 1_050), "{label}");
    }
}

#[test]
fn a_focus_loss_on_a_window_that_is_not_visible_never_arms_the_refusal() {
    // The window was already hidden (Escape / close button earlier): a late blur is not a press-close race.
    for ctx in [
        Ctx { visible: false, motion_allowed: true },
        Ctx { visible: false, motion_allowed: false },
    ] {
        let mut machine = Machine::new();
        machine.request(AUDIO, Reason::FocusLoss, 1_000, ctx);
        assert!(!machine.refuse_show(AUDIO, 1_050), "{ctx:?}");
    }
    let mut machine = Machine::new();
    machine.request(AUDIO, Reason::CloseButton, 900, visible());
    machine.request(AUDIO, Reason::FocusLoss, 1_000, Ctx { visible: false, motion_allowed: true });
    assert!(!machine.refuse_show(AUDIO, 1_050));
    machine.request(AUDIO, Reason::FocusLoss, 2_000, visible());
    assert!(machine.refuse_show(AUDIO, 2_050), "a visible blur still arms it");
}
