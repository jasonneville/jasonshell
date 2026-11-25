//! Tier 3 item 6: pure backdrop decision (RED until `src/backdrop/policy.rs` exists).
//!
//! Included by path; `policy.rs` must be `std`-only. See item6-contract.md section B.
#![allow(dead_code)]

#[path = "../src/backdrop/policy.rs"]
mod policy;

use policy::*;

const WIN10_19045: u32 = 19045;
const WIN11_21H2: u32 = 22000;
const WIN11_22H2: u32 = 22621;
const WIN11_24H2: u32 = 26100;

const POPUPS: [&str; 6] = [
    "search-panel",
    "audio-panel",
    "calendar-panel",
    "tray-panel",
    "quick-launch-panel",
    "speech-history-panel",
];
const MAIN_WINDOWS: [&str; 3] = ["settings-panel", "command-panel", "process-manager"];
const INELIGIBLE: [&str; 8] = [
    "top-bar",
    "bottom-bar",
    "context-menu-overlay",
    "speech-indicator",
    "task-gallery",
    "task-preview",
    "terminal-panel",
    "stack-popup",
];

fn env(build: u32) -> Env {
    Env {
        build,
        transparency_effects: true,
        high_contrast: false,
        battery_saver: false,
        remote_session: false,
        preference: Preference::Auto,
        effect_failed: false,
    }
}

#[test]
fn windows_11_22h2_uses_acrylic_for_popups_and_mica_for_main_windows() {
    for build in [WIN11_22H2, WIN11_24H2] {
        for label in POPUPS {
            assert_eq!(
                backdrop_for(label, &env(build)),
                Backdrop::Acrylic,
                "{label} {build}"
            );
        }
        for label in MAIN_WINDOWS {
            assert_eq!(
                backdrop_for(label, &env(build)),
                Backdrop::Mica,
                "{label} {build}"
            );
        }
    }
}

#[test]
fn ineligible_surfaces_are_always_opaque() {
    for label in INELIGIBLE.into_iter().chain(["not-a-window", ""]) {
        for build in [WIN10_19045, WIN11_22H2, WIN11_24H2] {
            assert_eq!(
                backdrop_for(label, &env(build)),
                Backdrop::Opaque,
                "{label} {build}"
            );
        }
    }
}

fn on(build: u32) -> Env {
    Env {
        preference: Preference::On,
        ..env(build)
    }
}

fn overrides() -> [(&'static str, fn(&mut Env)); 5] {
    [
        ("high contrast", |e| e.high_contrast = true),
        ("transparency effects off", |e| {
            e.transparency_effects = false
        }),
        ("battery saver", |e| e.battery_saver = true),
        ("remote session", |e| e.remote_session = true),
        ("effect failed", |e| e.effect_failed = true),
    ]
}

#[test]
fn each_opaque_trigger_wins_on_a_capable_os_for_every_preference() {
    for (name, apply) in overrides() {
        for preference in [Preference::Auto, Preference::On] {
            for build in [WIN10_19045, WIN11_22H2] {
                let mut e = env(build);
                e.preference = preference;
                apply(&mut e);
                for label in POPUPS.into_iter().chain(MAIN_WINDOWS) {
                    assert_eq!(
                        backdrop_for(label, &e),
                        Backdrop::Opaque,
                        "{name} {preference:?} {build} {label}"
                    );
                }
                assert_eq!(decide(&e), Backdrop::Opaque, "{name}");
            }
        }
    }
}

#[test]
fn preference_off_is_always_opaque() {
    for build in [WIN10_19045, WIN11_22H2, WIN11_24H2] {
        let mut e = env(build);
        e.preference = Preference::Off;
        for label in POPUPS.into_iter().chain(MAIN_WINDOWS) {
            assert_eq!(backdrop_for(label, &e), Backdrop::Opaque, "{label} {build}");
        }
    }
}

#[test]
fn auto_is_opaque_before_22h2_including_windows_10() {
    for build in [17763, WIN10_19045, 21999, WIN11_21H2, 22523, 22620] {
        for label in ["audio-panel", "settings-panel"] {
            assert_eq!(
                backdrop_for(label, &env(build)),
                if WIN10_BLUR_AUTO && build < WIN11_21H2 {
                    Backdrop::BlurFallback
                } else {
                    Backdrop::Opaque
                },
                "{label} {build}"
            );
        }
    }
}

#[test]
fn windows_10_blur_is_not_automatic() {
    // item6-contract.md: SetWindowCompositionAttribute cannot report failure, so only an explicit "on" enables it.
    assert!(!WIN10_BLUR_AUTO);
}

#[test]
fn on_enables_the_blur_fallback_where_the_api_exists_and_never_mica_or_acrylic() {
    for build in [17763, 18362, WIN10_19045, 21999, WIN11_21H2, 22523, 22620] {
        for label in POPUPS.into_iter().chain(MAIN_WINDOWS) {
            assert_eq!(
                backdrop_for(label, &on(build)),
                Backdrop::BlurFallback,
                "{label} {build}"
            );
        }
    }
}

#[test]
fn on_changes_nothing_on_windows_11_22h2_and_later() {
    for build in [WIN11_22H2, WIN11_24H2] {
        for label in POPUPS.into_iter().chain(MAIN_WINDOWS) {
            assert_eq!(
                backdrop_for(label, &on(build)),
                backdrop_for(label, &env(build))
            );
        }
    }
}

#[test]
fn on_below_1809_is_opaque_and_never_widens_eligibility() {
    for build in [0, 7601, 17134, 17762] {
        assert_eq!(
            backdrop_for("audio-panel", &on(build)),
            Backdrop::Opaque,
            "{build}"
        );
    }
    for label in INELIGIBLE {
        assert_eq!(
            backdrop_for(label, &on(WIN10_19045)),
            Backdrop::Opaque,
            "{label}"
        );
    }
}

#[test]
fn creation_decision_tracks_the_backdrop() {
    // Eligible windows are built transparent-capable only when the decision at creation allows a backdrop.
    assert!(!builds_transparent("audio-panel", &env(WIN10_19045)));
    assert!(builds_transparent("audio-panel", &on(WIN10_19045)));
    assert!(builds_transparent("settings-panel", &env(WIN11_22H2)));
    let mut off = env(WIN11_22H2);
    off.preference = Preference::Off;
    assert!(!builds_transparent("settings-panel", &off));
    assert!(
        !builds_transparent("task-gallery", &env(WIN11_22H2)),
        "ineligible windows keep their existing build"
    );
}

#[test]
fn a_preference_change_that_needs_a_different_window_build_is_reported() {
    // Opaque -> backdrop needs a transparent-capable window; backdrop -> Opaque only clears the effect.
    assert_eq!(
        rebuild_needed(Backdrop::Opaque, Backdrop::Acrylic, false),
        true
    );
    assert_eq!(
        rebuild_needed(Backdrop::Opaque, Backdrop::Acrylic, true),
        false
    );
    assert_eq!(
        rebuild_needed(Backdrop::Acrylic, Backdrop::Mica, true),
        false
    );
    assert_eq!(
        rebuild_needed(Backdrop::Mica, Backdrop::Opaque, true),
        false
    );
    assert_eq!(
        rebuild_needed(Backdrop::Opaque, Backdrop::Opaque, false),
        false
    );
}

#[test]
fn decide_is_the_popup_choice_and_never_exceeds_it() {
    assert_eq!(decide(&env(WIN11_22H2)), Backdrop::Acrylic);
    assert_eq!(
        decide(&env(WIN10_19045)),
        backdrop_for("audio-panel", &env(WIN10_19045))
    );
}

#[test]
fn transitions_apply_clear_or_keep() {
    assert_eq!(transition(Backdrop::Opaque, Backdrop::Opaque), Step::None);
    assert_eq!(transition(Backdrop::Acrylic, Backdrop::Acrylic), Step::None);
    assert_eq!(
        transition(Backdrop::Opaque, Backdrop::Acrylic),
        Step::Apply(Backdrop::Acrylic)
    );
    assert_eq!(
        transition(Backdrop::Acrylic, Backdrop::Mica),
        Step::Apply(Backdrop::Mica)
    );
    assert_eq!(transition(Backdrop::Mica, Backdrop::Opaque), Step::Clear);
    assert_eq!(
        transition(Backdrop::BlurFallback, Backdrop::Opaque),
        Step::Clear
    );
}

#[test]
fn live_changes_flip_the_decision_both_ways() {
    let mut e = env(WIN11_22H2);
    assert_eq!(backdrop_for("audio-panel", &e), Backdrop::Acrylic);
    e.battery_saver = true;
    assert_eq!(backdrop_for("audio-panel", &e), Backdrop::Opaque);
    e.battery_saver = false;
    e.remote_session = true;
    assert_eq!(backdrop_for("audio-panel", &e), Backdrop::Opaque);
    e.remote_session = false;
    assert_eq!(backdrop_for("audio-panel", &e), Backdrop::Acrylic);
}

#[test]
fn eligible_labels_are_the_nine_panels() {
    let mut labels: Vec<_> = ELIGIBLE_LABELS.to_vec();
    labels.sort_unstable();
    let mut expected: Vec<_> = POPUPS.into_iter().chain(MAIN_WINDOWS).collect();
    expected.sort_unstable();
    assert_eq!(labels, expected);
}
