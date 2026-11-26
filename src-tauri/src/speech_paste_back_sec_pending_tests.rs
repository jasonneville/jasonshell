//! Lane C review follow-up tests that need seams the fixer has not landed yet. NOT wired into `main.rs`.
//!
//! When the side-aware modifier plan lands, adapt the names below to the real seam and wire with
//! `#[cfg(test)] mod speech_paste_back_sec_pending_tests;`. Assumed seam (speech_target.rs):
//!
//! - `HeldModifiers { ctrl, lalt, ralt, lshift, rshift, lwin, rwin: bool }` (Default, Copy, PartialEq)
//! - `modifier_release_plan(held, waited) -> ModifierPlan` (as today; ForceKeyUps carries the sides to release,
//!   never ctrl)
//! - `modifier_release_inputs(held: HeldModifiers) -> Vec<KeyStroke>` pure input builder, where
//!   `KeyStroke { vk: u16, key_up: bool, extended: bool }`.
//!
//! Behaviour asserted: only held sides get key-ups; right Alt (VK_RMENU 0xA5) and right Win (VK_RWIN 0x5C)
//! are extended keys; Ctrl is never touched; a masking keystroke (VK 0xE8, down+up) precedes the first Alt or
//! Win key-up so the release does not open the menu bar / Start menu.
#![cfg(target_os = "windows")]

use crate::speech_target::{
    modifier_release_inputs, modifier_release_plan, HeldModifiers, ModifierPlan,
    MODIFIER_RELEASE_MAX_WAIT,
};

const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;
const VK_LSHIFT: u16 = 0xA0;
const VK_RSHIFT: u16 = 0xA1;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
const VK_CONTROL_FAMILY: [u16; 3] = [0x11, 0xA2, 0xA3];
const VK_MASK: u16 = 0xE8;

fn only(f: impl FnOnce(&mut HeldModifiers)) -> HeldModifiers {
    let mut held = HeldModifiers::default();
    f(&mut held);
    held
}

#[test]
fn plan_force_releases_only_the_sides_that_are_held() {
    let held = only(|h| h.ralt = true);
    assert_eq!(
        modifier_release_plan(held, MODIFIER_RELEASE_MAX_WAIT),
        ModifierPlan::ForceKeyUps(held)
    );
}

#[test]
fn only_held_sides_get_key_ups_and_ctrl_is_never_touched() {
    let held = HeldModifiers {
        ctrl: true,
        lalt: true,
        rshift: true,
        ..HeldModifiers::default()
    };
    let strokes = modifier_release_inputs(held);
    let ups: Vec<u16> = strokes
        .iter()
        .filter(|s| s.key_up && s.vk != VK_MASK)
        .map(|s| s.vk)
        .collect();
    assert!(ups.contains(&VK_LMENU) && ups.contains(&VK_RSHIFT));
    assert!(!ups.contains(&VK_RMENU) && !ups.contains(&VK_LSHIFT));
    assert!(strokes.iter().all(|s| !VK_CONTROL_FAMILY.contains(&s.vk)));
}

#[test]
fn right_alt_and_right_win_are_sent_as_extended_keys() {
    let strokes = modifier_release_inputs(only(|h| {
        h.ralt = true;
        h.rwin = true;
    }));
    for vk in [VK_RMENU, VK_RWIN] {
        let stroke = strokes
            .iter()
            .find(|s| s.vk == vk && s.key_up)
            .expect("key-up planned");
        assert!(stroke.extended, "{vk:#x} must carry KEYEVENTF_EXTENDEDKEY");
    }
    let left = modifier_release_inputs(only(|h| h.lwin = true));
    assert!(
        !left
            .iter()
            .find(|s| s.vk == VK_LWIN && s.key_up)
            .expect("lwin up")
            .extended
    );
}

#[test]
fn masking_keystroke_precedes_any_win_or_alt_release() {
    for held in [
        only(|h| h.lwin = true),
        only(|h| h.rwin = true),
        only(|h| h.lalt = true),
        only(|h| h.ralt = true),
    ] {
        let strokes = modifier_release_inputs(held);
        let mask = strokes
            .iter()
            .position(|s| s.vk == VK_MASK)
            .expect("mask planned");
        let first_release = strokes
            .iter()
            .position(|s| s.key_up && s.vk != VK_MASK)
            .expect("release planned");
        assert!(
            mask < first_release,
            "mask must come before the Win/Alt key-up"
        );
    }
    // Shift alone needs no mask.
    assert!(modifier_release_inputs(only(|h| h.lshift = true))
        .iter()
        .all(|s| s.vk != VK_MASK));
}

#[test]
fn nothing_blocking_held_builds_no_inputs() {
    assert!(modifier_release_inputs(HeldModifiers::default()).is_empty());
    assert!(modifier_release_inputs(only(|h| h.ctrl = true)).is_empty());
}
