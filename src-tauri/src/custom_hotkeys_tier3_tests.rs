//! Tier 3 item 4 (C) RED tests: user-set hotkeys, data model, validation, ids and the all-or-nothing registration plan.
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod custom_hotkeys;`
//!   `#[cfg(test)] #[path = "custom_hotkeys_tier3_tests.rs"] mod custom_hotkeys_tier3_tests;`
//! Pure module (no Win32): `custom_hotkeys.rs` owns validation, the native id range and `apply_registration`, a planner
//! that drives an injected `HotkeyOs` so the production message thread and the tests share one rollback algorithm.
//! Contract: item4-contract.md section C.

use crate::custom_hotkeys::{
    apply_registration, capture_action_name, native_id, slot_for_native_id,
    validate_custom_hotkeys, CustomHotkey, HotkeyOs, Slot, CUSTOM_NATIVE_ID_BASE,
    MAX_CUSTOM_HOTKEYS, RESERVED_BINDINGS,
};
use crate::settings::{CanonicalHotkeyBinding, StandardHotkeySettings};
use crate::shell_action::ShellActionKind;
use std::collections::{BTreeMap, BTreeSet};

fn hk(id: &str, binding: &str, kind: ShellActionKind, target: Option<&str>) -> CustomHotkey {
    CustomHotkey {
        id: id.to_string(),
        binding: CanonicalHotkeyBinding(binding.to_string()),
        action: kind,
        target: target.map(str::to_string),
    }
}

fn mute(id: &str, binding: &str) -> CustomHotkey {
    hk(id, binding, ShellActionKind::SetMute, Some("toggle"))
}

fn standard() -> StandardHotkeySettings {
    StandardHotkeySettings::default()
}

fn code(result: Result<Vec<CustomHotkey>, crate::custom_hotkeys::CustomHotkeyError>) -> String {
    result
        .expect_err("expected a validation error")
        .code()
        .to_string()
}

// ---------------------------------------------------------------- data model and ids

#[test]
fn the_cap_is_sixteen_and_the_native_id_range_is_outside_the_standard_one() {
    assert_eq!(MAX_CUSTOM_HOTKEYS, 16);
    assert_eq!(CUSTOM_NATIVE_ID_BASE, 101);
    assert_eq!(native_id(0), 101);
    assert_eq!(native_id(15), 116);
    for standard_id in 1..=8 {
        assert_eq!(slot_for_native_id(standard_id), None, "{standard_id}");
    }
    for gap in [0, 9, 50, 100, 117, 200, -1] {
        assert_eq!(slot_for_native_id(gap), None, "{gap}");
    }
    for slot in 0..16 {
        assert_eq!(slot_for_native_id(native_id(slot)), Some(slot));
    }
}

#[test]
fn capture_events_name_a_custom_binding_by_its_stable_id_not_its_position() {
    assert_eq!(capture_action_name("work-1"), "custom:work-1");
}

#[test]
fn the_json_shape_is_camel_case_strict_and_round_trips() {
    let value = serde_json::json!({
        "id": "mute-key",
        "binding": "Alt+M",
        "action": "setMute",
        "target": "toggle"
    });
    let parsed: CustomHotkey = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(parsed.action, ShellActionKind::SetMute);
    assert_eq!(serde_json::to_value(&parsed).unwrap(), value);
    // A binding without a target serializes the target as null, never omitted (explicit shape).
    let no_target = hk("open-search", "Alt+K", ShellActionKind::ShowSearch, None);
    assert_eq!(
        serde_json::to_value(&no_target).unwrap()["target"],
        serde_json::Value::Null
    );
    // Unknown fields and unknown actions are rejected, so a typo cannot silently become a different action.
    let mut extra = value.clone();
    extra["command"] = "cmd.exe".into();
    assert!(serde_json::from_value::<CustomHotkey>(extra).is_err());
    let mut unknown = value;
    unknown["action"] = "deleteWorkspace".into();
    assert!(serde_json::from_value::<CustomHotkey>(unknown).is_err());
}

// ---------------------------------------------------------------- validation

#[test]
fn an_empty_list_and_a_full_list_are_valid_and_keep_their_order() {
    assert!(validate_custom_hotkeys(Vec::new(), &standard())
        .unwrap()
        .is_empty());
    let letters = "EFGHIJKLMNOPQRTU";
    let full: Vec<_> = letters
        .chars()
        .enumerate()
        .map(|(i, c)| mute(&format!("k{i}"), &format!("Ctrl+{c}")))
        .collect();
    assert_eq!(full.len(), 16);
    let validated = validate_custom_hotkeys(full.clone(), &standard()).unwrap();
    let ids: Vec<_> = validated.iter().map(|h| h.id.clone()).collect();
    let expected: Vec<_> = (0..16).map(|i| format!("k{i}")).collect();
    assert_eq!(ids, expected);
}

#[test]
fn the_seventeenth_binding_is_rejected() {
    let letters = "EFGHIJKLMNOPQRTUW";
    let list: Vec<_> = letters
        .chars()
        .enumerate()
        .map(|(i, c)| mute(&format!("k{i}"), &format!("Ctrl+{c}")))
        .collect();
    assert_eq!(list.len(), 17);
    assert_eq!(code(validate_custom_hotkeys(list, &standard())), "tooMany");
}

#[test]
fn bindings_are_canonicalized_before_persisting() {
    let validated = validate_custom_hotkeys(
        vec![
            mute("a", "control+m"),
            mute("b", " alt + n "),
            mute("c", "CTRL+backquote"),
        ],
        &standard(),
    )
    .unwrap();
    let chords: Vec<_> = validated.iter().map(|h| h.binding.0.as_str()).collect();
    assert_eq!(chords, ["Ctrl+M", "Alt+N", "Ctrl+Backquote"]);
}

#[test]
fn invalid_chords_are_rejected_with_the_offending_id() {
    for bad in [
        "",
        "M",
        "Alt",
        "Alt+",
        "Ctrl+Alt+M",
        "Shift+M",
        "Win+M",
        "Alt+Shift+M",
        "Alt+F4",
        "Alt+Tab",
        "Alt+Up",
        "Alt+MM",
        "Alt+\u{e9}",
        "Alt+M\n",
        "Alt+\u{0}",
    ] {
        let error =
            validate_custom_hotkeys(vec![mute("bad-one", bad)], &standard()).expect_err(bad);
        assert_eq!(error.code(), "badBinding", "{bad:?}");
        assert!(error.to_string().contains("bad-one"), "{error}");
    }
}

#[test]
fn ids_are_short_lowercase_slugs_and_unique() {
    let long = "a".repeat(33);
    for bad in [
        "",
        "UPPER",
        "has space",
        "../x",
        "-lead",
        "trail-",
        "a/b",
        "a;b",
        long.as_str(),
    ] {
        assert_eq!(
            code(validate_custom_hotkeys(
                vec![mute(bad, "Alt+M")],
                &standard()
            )),
            "badId",
            "{bad:?}"
        );
    }
    assert_eq!(
        code(validate_custom_hotkeys(
            vec![mute("same", "Alt+M"), mute("same", "Alt+N")],
            &standard()
        )),
        "duplicateId"
    );
    assert!(validate_custom_hotkeys(vec![mute(&"a".repeat(32), "Alt+M")], &standard()).is_ok());
}

#[test]
fn a_custom_binding_may_not_take_any_of_the_eight_standard_chords() {
    let settings = standard();
    let chords = [
        ("Ctrl+Space", "Search"),
        ("Alt+Backquote", "Terminal"),
        ("Alt+1", "Stack Browser"),
        ("Ctrl+D", "Speech transcription"),
        ("Alt+S", "Screen snipping"),
        ("Alt+P", "Process Manager"),
        ("Alt+O", "Settings"),
        ("Alt+Q", "Quick Commands"),
    ];
    for (chord, owner) in chords {
        let error = validate_custom_hotkeys(vec![mute("mine", chord)], &settings).unwrap_err();
        assert_eq!(error.code(), "conflictsWithStandard", "{chord}");
        let text = error.to_string();
        assert!(
            text.contains("mine") && text.contains(chord) && text.contains(owner),
            "{text}"
        );
    }
}

#[test]
fn the_conflict_check_follows_the_standard_chords_the_user_actually_set() {
    let mut settings = standard();
    settings.search = CanonicalHotkeyBinding("Alt+M".into());
    assert_eq!(
        code(validate_custom_hotkeys(
            vec![mute("mine", "Alt+M")],
            &settings
        )),
        "conflictsWithStandard"
    );
    // The chord search gave up is free again.
    assert!(validate_custom_hotkeys(vec![mute("mine", "Ctrl+Space")], &settings).is_ok());
}

#[test]
fn two_custom_bindings_cannot_share_a_chord_in_any_spelling() {
    assert_eq!(
        code(validate_custom_hotkeys(
            vec![mute("a", "Alt+M"), mute("b", "alt+m")],
            &standard()
        )),
        "conflictsWithCustom"
    );
    let error = validate_custom_hotkeys(vec![mute("a", "Alt+M"), mute("b", "Alt+M")], &standard())
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("a") && text.contains("b") && text.contains("Alt+M"),
        "{text}"
    );
}

#[test]
fn windows_reserved_chords_are_rejected() {
    for chord in [
        "Ctrl+A",
        "Ctrl+C",
        "Ctrl+V",
        "Ctrl+X",
        "Ctrl+Y",
        "Ctrl+Z",
        "Alt+Space",
    ] {
        assert!(
            RESERVED_BINDINGS.contains(&chord),
            "{chord} must be reserved"
        );
        assert_eq!(
            code(validate_custom_hotkeys(
                vec![mute("mine", chord)],
                &standard()
            )),
            "reserved",
            "{chord}"
        );
    }
    let unique: BTreeSet<_> = RESERVED_BINDINGS.iter().collect();
    assert_eq!(unique.len(), RESERVED_BINDINGS.len());
}

#[test]
fn only_bindable_actions_are_accepted() {
    use ShellActionKind::*;
    for kind in [
        Status,
        ListQuickCommands,
        ListThemes,
        Providers,
        SearchQuery,
        ToggleSpeech,
    ] {
        let target = if kind == SearchQuery { Some("x") } else { None };
        assert_eq!(
            code(validate_custom_hotkeys(
                vec![hk("mine", "Alt+M", kind, target)],
                &standard()
            )),
            "notBindable",
            "{kind:?}"
        );
    }
    for (kind, target) in [
        (ShowSearch, None),
        (ToggleTerminal, None),
        (ToggleStackBrowser, None),
        (ToggleQuickCommands, None),
        (ShowSettings, None),
        (ShowProcessManager, None),
        (StartSnip, None),
        (RunQuickCommand, Some("build")),
        (StopQuickCommand, Some("build")),
        (SetVolume, Some("30")),
        (SetMute, Some("on")),
        (SetTheme, Some("base-dark")),
        (SnapWindow, Some("left-third")),
        (OpenStack, Some(r"C:\Users")),
        (ToggleVoiceCommand, None),
    ] {
        assert!(
            validate_custom_hotkeys(vec![hk("mine", "Alt+M", kind, target)], &standard()).is_ok(),
            "{kind:?}"
        );
    }
}

#[test]
fn targets_follow_the_same_rules_as_the_cli_without_requiring_the_target_to_exist() {
    use ShellActionKind::*;
    let bad = [
        (RunQuickCommand, None),
        (RunQuickCommand, Some("Not A Slug")),
        (SetVolume, Some("101")),
        (SetMute, Some("maybe")),
        (SnapWindow, Some("minimize")),
        (OpenStack, Some(r"\\server\share")),
        (ShowSearch, Some("unexpected")),
    ];
    for (kind, target) in bad {
        assert_eq!(
            code(validate_custom_hotkeys(
                vec![hk("mine", "Alt+M", kind, target)],
                &standard()
            )),
            "badTarget",
            "{kind:?} {target:?}"
        );
    }
    // A quick command or theme that was deleted later must not make Save fail.
    assert!(validate_custom_hotkeys(
        vec![hk(
            "mine",
            "Alt+M",
            RunQuickCommand,
            Some("does-not-exist-yet")
        )],
        &standard()
    )
    .is_ok());
}

#[test]
fn at_most_one_voice_command_binding() {
    let voice = |id: &str, chord: &str| hk(id, chord, ShellActionKind::ToggleVoiceCommand, None);
    assert!(validate_custom_hotkeys(vec![voice("v1", "Alt+V")], &standard()).is_ok());
    assert_eq!(
        code(validate_custom_hotkeys(
            vec![voice("v1", "Alt+V"), voice("v2", "Alt+B")],
            &standard()
        )),
        "duplicateVoice"
    );
}

#[test]
fn the_first_error_names_the_offending_binding_so_the_ui_can_point_at_it() {
    let list = vec![
        mute("fine", "Alt+M"),
        mute("broken", "Alt+Q"),
        mute("also-broken", "Ctrl+C"),
    ];
    let error = validate_custom_hotkeys(list, &standard()).unwrap_err();
    assert!(error.to_string().contains("broken"), "{error}");
    assert_eq!(error.binding_id(), Some("broken"));
}

// ---------------------------------------------------------------- registration planner

/// A fake OS: one chord can belong to one id, and `blocked` models chords owned by another application.
struct FakeOs {
    owners: BTreeMap<String, i32>,
    blocked: BTreeSet<String>,
    calls: Vec<String>,
}

impl FakeOs {
    fn new(active: &[Slot]) -> Self {
        let mut os = Self {
            owners: BTreeMap::new(),
            blocked: BTreeSet::new(),
            calls: Vec::new(),
        };
        for slot in active {
            os.owners.insert(slot.binding.clone(), slot.native_id);
        }
        os
    }
    fn registered(&self) -> BTreeMap<i32, String> {
        self.owners.iter().map(|(b, id)| (*id, b.clone())).collect()
    }
}

impl HotkeyOs for FakeOs {
    fn register(&mut self, native_id: i32, binding: &str) -> Result<(), String> {
        self.calls.push(format!("register {native_id} {binding}"));
        if self.blocked.contains(binding) || self.owners.contains_key(binding) {
            return Err("already in use by another application".to_string());
        }
        self.owners.insert(binding.to_string(), native_id);
        Ok(())
    }
    fn unregister(&mut self, native_id: i32) {
        self.calls.push(format!("unregister {native_id}"));
        self.owners.retain(|_, id| *id != native_id);
    }
}

fn slot(native_id: i32, binding: &str) -> Slot {
    Slot {
        native_id,
        binding: binding.to_string(),
    }
}

fn standard_slots() -> Vec<Slot> {
    [
        "Ctrl+Space",
        "Alt+Backquote",
        "Alt+1",
        "Ctrl+D",
        "Alt+S",
        "Alt+P",
        "Alt+O",
        "Alt+Q",
    ]
    .iter()
    .enumerate()
    .map(|(i, b)| slot(i as i32 + 1, b))
    .collect()
}

#[test]
fn a_fresh_install_registers_the_eight_standard_and_sixteen_custom_chords() {
    let mut desired = standard_slots();
    let letters = "EFGHIJKLMNOPQRTU";
    for (i, c) in letters.chars().enumerate() {
        desired.push(slot(native_id(i), &format!("Ctrl+{c}")));
    }
    assert_eq!(desired.len(), 24);
    let mut os = FakeOs::new(&[]);
    let active = apply_registration(&mut os, &[], &desired).unwrap();
    assert_eq!(active, desired);
    assert_eq!(os.registered().len(), 24);
}

#[test]
fn unchanged_slots_are_never_touched() {
    let mut previous = standard_slots();
    previous.push(slot(native_id(0), "Alt+M"));
    let mut os = FakeOs::new(&previous);
    let mut desired = previous.clone();
    desired.push(slot(native_id(1), "Alt+N"));
    apply_registration(&mut os, &previous, &desired).unwrap();
    assert_eq!(os.calls, vec![format!("register {} Alt+N", native_id(1))]);
}

#[test]
fn removed_bindings_are_unregistered() {
    let mut previous = standard_slots();
    previous.push(slot(native_id(0), "Alt+M"));
    let mut os = FakeOs::new(&previous);
    let desired = standard_slots();
    let active = apply_registration(&mut os, &previous, &desired).unwrap();
    assert_eq!(active, desired);
    assert!(!os.registered().contains_key(&native_id(0)));
}

#[test]
fn two_bindings_can_swap_chords_in_one_save() {
    let previous = vec![slot(native_id(0), "Alt+M"), slot(native_id(1), "Alt+N")];
    let mut os = FakeOs::new(&previous);
    let desired = vec![slot(native_id(0), "Alt+N"), slot(native_id(1), "Alt+M")];
    let active = apply_registration(&mut os, &previous, &desired).unwrap();
    assert_eq!(active, desired);
    assert_eq!(os.registered()[&native_id(0)], "Alt+N");
    assert_eq!(os.registered()[&native_id(1)], "Alt+M");
}

#[test]
fn one_failing_binding_rolls_everything_back_and_names_exactly_that_binding() {
    let mut previous = standard_slots();
    previous.push(slot(native_id(0), "Alt+M"));
    let mut os = FakeOs::new(&previous);
    os.blocked.insert("Alt+X".to_string());
    let before = os.registered();
    let mut desired = standard_slots();
    desired.push(slot(native_id(0), "Alt+N")); // would succeed
    desired.push(slot(native_id(1), "Alt+X")); // taken by another application
    let failure = apply_registration(&mut os, &previous, &desired).unwrap_err();
    assert_eq!(failure.failed.len(), 1);
    assert_eq!(failure.failed[0].native_id, native_id(1));
    assert_eq!(failure.failed[0].binding, "Alt+X");
    assert!(!failure.failed[0].reason.is_empty());
    assert!(failure.rollback_failed.is_empty());
    assert_eq!(
        os.registered(),
        before,
        "previous registrations must be restored exactly"
    );
}

#[test]
fn every_failing_binding_is_reported_not_just_the_first() {
    let previous = standard_slots();
    let mut os = FakeOs::new(&previous);
    os.blocked.insert("Alt+X".to_string());
    os.blocked.insert("Alt+Y".to_string());
    let mut desired = standard_slots();
    desired.push(slot(native_id(0), "Alt+X"));
    desired.push(slot(native_id(1), "Alt+M"));
    desired.push(slot(native_id(2), "Alt+Y"));
    let failure = apply_registration(&mut os, &previous, &desired).unwrap_err();
    let failed: Vec<_> = failure.failed.iter().map(|f| f.binding.as_str()).collect();
    assert_eq!(failed, ["Alt+X", "Alt+Y"]);
    assert_eq!(os.registered().len(), 8);
}

#[test]
fn a_standard_slot_failure_also_rolls_back_the_custom_ones() {
    let mut previous = standard_slots();
    previous.push(slot(native_id(0), "Alt+M"));
    let mut os = FakeOs::new(&previous);
    os.blocked.insert("Alt+Z".to_string());
    let before = os.registered();
    let mut desired = standard_slots();
    desired[5] = slot(6, "Alt+Z"); // Process Manager moves to a chord another app owns
    desired.push(slot(native_id(0), "Alt+N"));
    let failure = apply_registration(&mut os, &previous, &desired).unwrap_err();
    assert_eq!(failure.failed.len(), 1);
    assert_eq!(failure.failed[0].native_id, 6);
    assert_eq!(os.registered(), before);
}

#[test]
fn a_rollback_that_cannot_restore_a_chord_is_reported_separately() {
    let previous = vec![slot(native_id(0), "Alt+M"), slot(native_id(1), "Alt+N")];
    let mut os = FakeOs::new(&previous);
    os.blocked.insert("Alt+X".to_string());
    // Alt+M is released for the change, then another application grabs it before the rollback.
    let desired = vec![slot(native_id(0), "Alt+K"), slot(native_id(1), "Alt+X")];
    // Simulate the theft: once Alt+M is unregistered it becomes blocked.
    struct Thief(FakeOs);
    impl HotkeyOs for Thief {
        fn register(&mut self, id: i32, binding: &str) -> Result<(), String> {
            self.0.register(id, binding)
        }
        fn unregister(&mut self, id: i32) {
            self.0.unregister(id);
            if id == native_id(0) {
                self.0.blocked.insert("Alt+M".to_string());
            }
        }
    }
    let mut thief = Thief(os);
    let failure = apply_registration(&mut thief, &previous, &desired).unwrap_err();
    assert_eq!(failure.failed.len(), 1);
    assert_eq!(failure.rollback_failed.len(), 1);
    assert_eq!(failure.rollback_failed[0].binding, "Alt+M");
}

#[test]
fn the_planner_never_registers_a_chord_twice_for_two_ids() {
    let previous = standard_slots();
    let mut os = FakeOs::new(&previous);
    let mut desired = standard_slots();
    desired.push(slot(native_id(0), "Alt+Q")); // validation should have stopped this; the planner stays safe
    let failure = apply_registration(&mut os, &previous, &desired).unwrap_err();
    assert_eq!(failure.failed.len(), 1);
    assert_eq!(os.registered().len(), 8);
}
