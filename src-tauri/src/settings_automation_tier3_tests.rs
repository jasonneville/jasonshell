//! Tier 3 item 4 (B/C) RED tests: `automation` and `customHotkeys` in the persisted settings.
//!
//! UNWIRED on purpose. Wire at the bottom of `settings.rs` (private helpers are used):
//!   `#[cfg(test)] #[path = "settings_automation_tier3_tests.rs"] mod automation_tier3_tests;`
//! Required (contract B, C):
//!   `ShellSettings.automation: AutomationSettings { allow_mutations: bool, allow_voice_mutations: bool }` (camelCase,
//!     `#[serde(default, deny_unknown_fields)]`, both false);
//!   `ShellSettings.custom_hotkeys: Vec<CustomHotkey>` (`customHotkeys`, `#[serde(default)]`, empty);
//!   `save_hotkey_settings_transaction(path, hotkeys, custom, register(&Standard, &[Custom]), persist, restore)`
//!     replacing `save_standard_hotkeys_transaction`;
//!   `SaveStandardHotkeysRequest { hotkeys, custom_hotkeys, revision }` with `customHotkeys` explicit.
//! Writer rules: `save_unrelated_settings(.., panel = true)` (Settings window) may change `automation`; every other
//! writer preserves it; `customHotkeys` is only ever written by the hotkey transaction.

use super::*;
use crate::custom_hotkeys::CustomHotkey;
use crate::shell_action::ShellActionKind;
use serde_json::json;
use std::cell::Cell;

fn scratch_path(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "jasonshell-item4-settings-{}-{}-{name}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("settings.json")
}

fn custom(id: &str, binding: &str) -> CustomHotkey {
    CustomHotkey {
        id: id.to_string(),
        binding: CanonicalHotkeyBinding(binding.to_string()),
        action: ShellActionKind::SetMute,
        target: Some("toggle".to_string()),
    }
}

fn persist(path: &Path, settings: ShellSettings) -> Result<ShellSettings, String> {
    persist_settings_to_path(path, settings, MissingHotkeys::default())
}

fn with_automation(mutations: bool, voice: bool) -> ShellSettings {
    let mut settings = ShellSettings::default();
    settings.automation.allow_mutations = mutations;
    settings.automation.allow_voice_mutations = voice;
    settings
}

// ---------------------------------------------------------------- defaults and shape

#[test]
fn automation_is_off_and_there_are_no_custom_hotkeys_by_default() {
    let settings = ShellSettings::default();
    assert!(!settings.automation.allow_mutations);
    assert!(!settings.automation.allow_voice_mutations);
    assert!(settings.custom_hotkeys.is_empty());
    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(
        value["automation"],
        json!({"allowMutations": false, "allowVoiceMutations": false})
    );
    assert_eq!(value["customHotkeys"], json!([]));
}

#[test]
fn a_settings_file_from_before_these_fields_loads_with_the_safe_defaults_and_keeps_everything_else()
{
    let path = scratch_path("legacy");
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["search"]["resultLimit"] = json!(40);
    let object = value.as_object_mut().unwrap();
    object.remove("automation");
    object.remove("customHotkeys");
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load_settings_from_path(&path).unwrap();
    assert!(!loaded.automation.allow_mutations && !loaded.automation.allow_voice_mutations);
    assert!(loaded.custom_hotkeys.is_empty());
    assert_eq!(loaded.search.result_limit, 40);
    assert_eq!(loaded.hotkeys, StandardHotkeySettings::default());
}

#[test]
fn the_automation_section_is_strictly_typed() {
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["automation"] = json!({"allowMutations": "yes", "allowVoiceMutations": false});
    assert!(serde_json::from_value::<ShellSettings>(value).is_err());
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["automation"] =
        json!({"allowMutations": true, "allowVoiceMutations": false, "allowEverything": true});
    assert!(serde_json::from_value::<ShellSettings>(value).is_err());
}

#[test]
fn the_automation_flags_survive_a_save_and_load_round_trip() {
    let path = scratch_path("roundtrip");
    let saved = persist(&path, with_automation(true, false)).unwrap();
    assert!(saved.automation.allow_mutations && !saved.automation.allow_voice_mutations);
    let loaded = load_settings_from_path(&path).unwrap();
    assert_eq!(loaded.automation, saved.automation);
}

// ---------------------------------------------------------------- who may edit the setting

#[test]
fn only_the_settings_window_writer_can_change_the_automation_flags() {
    // panel = false is every other writer (command panel, bars, Rust-originated saves).
    let path = scratch_path("non-panel");
    persist(&path, ShellSettings::default()).unwrap();
    let saved = save_unrelated_settings(&path, with_automation(true, true), false).unwrap();
    assert!(!saved.automation.allow_mutations && !saved.automation.allow_voice_mutations);
    assert_eq!(
        load_settings_from_path(&path).unwrap().automation,
        AutomationSettings::default()
    );

    // An on flag is not reset by an unrelated writer that happens to carry the default.
    persist(&path, with_automation(true, true)).unwrap();
    let saved = save_unrelated_settings(&path, ShellSettings::default(), false).unwrap();
    assert!(saved.automation.allow_mutations && saved.automation.allow_voice_mutations);
}

#[test]
fn the_settings_panel_save_can_turn_each_flag_on_and_off() {
    let path = scratch_path("panel");
    persist(&path, ShellSettings::default()).unwrap();
    let saved = save_unrelated_settings(&path, with_automation(true, false), true).unwrap();
    assert!(saved.automation.allow_mutations && !saved.automation.allow_voice_mutations);
    let saved = save_unrelated_settings(&path, with_automation(true, true), true).unwrap();
    assert!(saved.automation.allow_voice_mutations);
    let saved = save_unrelated_settings(&path, with_automation(false, false), true).unwrap();
    assert!(!saved.automation.allow_mutations && !saved.automation.allow_voice_mutations);
    assert_eq!(
        load_settings_from_path(&path).unwrap().automation,
        AutomationSettings::default()
    );
}

#[test]
fn custom_hotkeys_are_never_changed_by_unrelated_or_panel_saves() {
    let path = scratch_path("custom-preserved");
    let mut base = ShellSettings::default();
    base.custom_hotkeys = vec![custom("mute-key", "Alt+M")];
    persist(&path, base).unwrap();
    for panel in [false, true] {
        let mut incoming = ShellSettings::default();
        incoming.custom_hotkeys = vec![custom("injected", "Alt+X")];
        let saved = save_unrelated_settings(&path, incoming, panel).unwrap();
        assert_eq!(saved.custom_hotkeys.len(), 1, "panel={panel}");
        assert_eq!(saved.custom_hotkeys[0].id, "mute-key", "panel={panel}");
    }
}

#[test]
fn the_hotkey_transaction_never_touches_the_automation_flags() {
    let path = scratch_path("hotkey-automation");
    persist(&path, with_automation(true, true)).unwrap();
    let saved = save_hotkey_settings_transaction(
        &path,
        StandardHotkeySettings::default(),
        vec![custom("mute-key", "Alt+M")],
        |_, _| Ok(()),
        persist,
        |_: ()| Ok(()),
    )
    .unwrap();
    assert!(saved.automation.allow_mutations && saved.automation.allow_voice_mutations);
    assert_eq!(saved.custom_hotkeys.len(), 1);
}

// ---------------------------------------------------------------- the hotkey transaction

#[test]
fn a_successful_save_persists_standard_and_custom_bindings_together() {
    let path = scratch_path("tx-ok");
    persist(&path, ShellSettings::default()).unwrap();
    let mut hotkeys = StandardHotkeySettings::default();
    hotkeys.search = CanonicalHotkeyBinding("Alt+K".into());
    let registered = Cell::new(false);
    let saved = save_hotkey_settings_transaction(
        &path,
        hotkeys.clone(),
        vec![custom("a", "Alt+M"), custom("b", "Alt+N")],
        |standard, customs| {
            assert_eq!(standard, &hotkeys);
            assert_eq!(customs.len(), 2);
            registered.set(true);
            Ok(())
        },
        persist,
        |_: ()| panic!("restore must not run on success"),
    )
    .unwrap();
    assert!(registered.get());
    assert_eq!(saved.hotkeys.search.0, "Alt+K");
    let loaded = load_settings_from_path(&path).unwrap();
    assert_eq!(loaded.hotkeys, hotkeys);
    assert_eq!(loaded.custom_hotkeys.len(), 2);
}

#[test]
fn a_registration_failure_changes_nothing_on_disk_and_never_calls_restore() {
    let path = scratch_path("tx-register-fails");
    let mut base = ShellSettings::default();
    base.custom_hotkeys = vec![custom("keep", "Alt+M")];
    persist(&path, base.clone()).unwrap();
    let before = std::fs::read(&path).unwrap();
    let error = save_hotkey_settings_transaction(
        &path,
        StandardHotkeySettings::default(),
        vec![custom("keep", "Alt+M"), custom("new", "Alt+X")],
        |_, _| Err("Alt+X (new): already in use by another application".to_string()),
        |_, _| panic!("persist must not run after a failed registration"),
        |_: ()| panic!("nothing was replaced, so there is nothing to restore"),
    )
    .unwrap_err();
    assert!(error.contains("Alt+X") && error.contains("new"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_persistence_failure_restores_the_previous_registrations_and_reports_the_error() {
    let path = scratch_path("tx-persist-fails");
    persist(&path, ShellSettings::default()).unwrap();
    let before = std::fs::read(&path).unwrap();
    let restored = Cell::new(0);
    let error = save_hotkey_settings_transaction(
        &path,
        StandardHotkeySettings::default(),
        vec![custom("a", "Alt+M")],
        |_, _| Ok("snapshot-token"),
        |_, _| Err("disk full".to_string()),
        |snapshot| {
            assert_eq!(snapshot, "snapshot-token");
            restored.set(restored.get() + 1);
            Ok(())
        },
    )
    .unwrap_err();
    assert!(error.contains("disk full"), "{error}");
    assert_eq!(restored.get(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_failed_restore_is_reported_truthfully() {
    let path = scratch_path("tx-restore-fails");
    persist(&path, ShellSettings::default()).unwrap();
    let error = save_hotkey_settings_transaction(
        &path,
        StandardHotkeySettings::default(),
        vec![custom("a", "Alt+M")],
        |_, _| Ok(()),
        |_, _| Err("disk full".to_string()),
        |_: ()| Err("could not re-register Alt+M".to_string()),
    )
    .unwrap_err();
    assert!(
        error.contains("disk full") && error.contains("Alt+M"),
        "{error}"
    );
    assert!(error.to_ascii_lowercase().contains("refresh"), "{error}");
}

#[test]
fn invalid_custom_lists_fail_before_any_registration() {
    let seventeen: Vec<_> = (0..17)
        .map(|i| {
            custom(
                &format!("k{i}"),
                &format!("Ctrl+{}", "EFGHIJKLMNOPQRTUW".chars().nth(i).unwrap()),
            )
        })
        .collect();
    for (name, list) in [
        ("too many", seventeen),
        ("standard conflict", vec![custom("a", "Alt+Q")]),
        ("reserved", vec![custom("a", "Ctrl+C")]),
        (
            "duplicate",
            vec![custom("a", "Alt+M"), custom("b", "Alt+M")],
        ),
        (
            "duplicate id",
            vec![custom("a", "Alt+M"), custom("a", "Alt+N")],
        ),
    ] {
        let path = scratch_path("tx-invalid");
        persist(&path, ShellSettings::default()).unwrap();
        let before = std::fs::read(&path).unwrap();
        let result = save_hotkey_settings_transaction(
            &path,
            StandardHotkeySettings::default(),
            list,
            |_, _| panic!("{name}: registration must not be attempted"),
            |_, _| panic!("{name}: persist must not be attempted"),
            |_: ()| panic!("{name}: restore must not be attempted"),
        );
        assert!(result.is_err(), "{name}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{name}");
    }
}

#[test]
fn the_standard_set_stays_strict_when_custom_bindings_are_present() {
    let path = scratch_path("tx-standard-dup");
    persist(&path, ShellSettings::default()).unwrap();
    let mut hotkeys = StandardHotkeySettings::default();
    hotkeys.terminal = hotkeys.search.clone();
    let result = save_hotkey_settings_transaction(
        &path,
        hotkeys,
        vec![custom("a", "Alt+M")],
        |_, _| panic!("must not register"),
        persist,
        |_: ()| Ok(()),
    );
    assert!(result.is_err());
}

// ---------------------------------------------------------------- the request

#[test]
fn the_save_request_requires_explicit_custom_hotkeys_and_rejects_unknown_fields() {
    let standard = json!({
        "search": "Ctrl+Space", "terminal": "Alt+Backquote", "stackBrowser": "Alt+1",
        "speechTranscription": "Ctrl+D", "snipping": "Alt+S", "processManager": "Alt+P",
        "settings": "Alt+O", "quickCommands": "Alt+Q"
    });
    let ok: SaveStandardHotkeysRequest = serde_json::from_value(json!({
        "hotkeys": standard, "customHotkeys": [], "revision": 3
    }))
    .unwrap();
    assert!(ok.custom_hotkeys.is_empty());
    // Omitting the list would silently delete the user's bindings on an old-shaped request.
    assert!(serde_json::from_value::<SaveStandardHotkeysRequest>(json!({
        "hotkeys": standard, "revision": 3
    }))
    .is_err());
    assert!(serde_json::from_value::<SaveStandardHotkeysRequest>(json!({
        "hotkeys": standard, "customHotkeys": [], "revision": 3, "automation": {"allowMutations": true}
    }))
    .is_err());
    // A custom entry cannot carry a command line.
    assert!(serde_json::from_value::<SaveStandardHotkeysRequest>(json!({
        "hotkeys": standard, "revision": 3,
        "customHotkeys": [{"id": "x", "binding": "Alt+M", "action": "setMute", "target": "on", "command": "cmd.exe"}]
    }))
    .is_err());
}

// ---------------------------------------------------------------- load safety (upgrade, hand edits)

#[test]
fn loading_drops_invalid_custom_entries_one_by_one_and_never_bricks_the_settings() {
    let path = scratch_path("load-invalid");
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["customHotkeys"] = json!([
        {"id": "fine", "binding": "Alt+M", "action": "setMute", "target": "toggle"},
        {"id": "takes-search", "binding": "Ctrl+Space", "action": "setMute", "target": "on"},
        {"id": "reserved", "binding": "Ctrl+C", "action": "setMute", "target": "on"},
        {"id": "fine", "binding": "Alt+N", "action": "setMute", "target": "on"},
        {"id": "bad-target", "binding": "Alt+B", "action": "setVolume", "target": "500"},
        {"id": "second-fine", "binding": "Alt+J", "action": "showSearch", "target": null}
    ]);
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load_settings_from_path(&path).unwrap();
    let ids: Vec<_> = loaded
        .custom_hotkeys
        .iter()
        .map(|h| h.id.as_str())
        .collect();
    assert_eq!(ids, ["fine", "second-fine"]);
    assert_eq!(
        loaded.hotkeys,
        StandardHotkeySettings::default(),
        "standard hotkeys untouched"
    );
}

#[test]
fn loading_keeps_at_most_sixteen_custom_entries() {
    let path = scratch_path("load-cap");
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    let letters = "EFGHIJKLMNOPQRTUW";
    value["customHotkeys"] = serde_json::Value::Array(
        letters
            .chars()
            .enumerate()
            .map(|(i, c)| json!({"id": format!("k{i}"), "binding": format!("Ctrl+{c}"), "action": "setMute", "target": "toggle"}))
            .collect(),
    );
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load_settings_from_path(&path).unwrap();
    assert_eq!(loaded.custom_hotkeys.len(), 16);
    assert_eq!(loaded.custom_hotkeys[15].id, "k15");
}

#[test]
fn an_unknown_future_action_in_a_downgraded_file_is_dropped_not_fatal() {
    let path = scratch_path("load-future");
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["customHotkeys"] = json!([
        {"id": "future", "binding": "Alt+M", "action": "somethingNewer", "target": null},
        {"id": "known", "binding": "Alt+N", "action": "showSearch", "target": null}
    ]);
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load_settings_from_path(&path).unwrap();
    let ids: Vec<_> = loaded
        .custom_hotkeys
        .iter()
        .map(|h| h.id.as_str())
        .collect();
    assert_eq!(ids, ["known"]);
}

// ---------------------------------------------------------------- damaged automation section and caller redaction

fn file_with_automation(section: serde_json::Value, name: &str) -> std::path::PathBuf {
    let path = scratch_path(name);
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["search"]["resultLimit"] = json!(33);
    value["automation"] = section;
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

#[test]
fn an_unreadable_automation_section_loads_with_both_switches_off_and_everything_else_intact() {
    for (name, section) in [
        ("string", json!("yes")),
        (
            "wrong-type",
            json!({"allowMutations": "true", "allowVoiceMutations": true}),
        ),
        (
            "unknown-key",
            json!({"allowMutations": true, "allowVoiceMutations": true, "root": true}),
        ),
        (
            "null-flag",
            json!({"allowMutations": null, "allowVoiceMutations": true}),
        ),
        ("array", json!([true, true])),
    ] {
        let path = file_with_automation(section, name);
        let loaded = load_settings_from_path(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            loaded.automation,
            AutomationSettings::default(),
            "{name}: damage must never turn a switch on"
        );
        assert_eq!(loaded.search.result_limit, 33, "{name}: the rest survives");
        assert_eq!(loaded.hotkeys, StandardHotkeySettings::default(), "{name}");
    }
}

#[test]
fn a_readable_automation_section_is_kept_exactly() {
    let path = file_with_automation(
        json!({"allowMutations": true, "allowVoiceMutations": false}),
        "readable",
    );
    let loaded = load_settings_from_path(&path).unwrap();
    assert!(loaded.automation.allow_mutations && !loaded.automation.allow_voice_mutations);
}

#[test]
fn a_damaged_section_is_not_resurrected_by_the_next_unrelated_save() {
    let path = file_with_automation(json!({"allowMutations": "true"}), "damaged-then-save");
    let saved = save_unrelated_settings(&path, ShellSettings::default(), false).unwrap();
    assert_eq!(saved.automation, AutomationSettings::default());
    assert_eq!(
        load_settings_from_path(&path).unwrap().automation,
        AutomationSettings::default()
    );
}

fn with_targets() -> ShellSettings {
    let mut settings = ShellSettings::default();
    settings.custom_hotkeys = vec![
        CustomHotkey {
            id: "open-work".into(),
            binding: CanonicalHotkeyBinding("Alt+W".into()),
            action: ShellActionKind::OpenStack,
            target: Some(r"C:\Users\me\private-folder".into()),
        },
        CustomHotkey {
            id: "build".into(),
            binding: CanonicalHotkeyBinding("Alt+B".into()),
            action: ShellActionKind::RunQuickCommand,
            target: Some("payroll-secret".into()),
        },
    ];
    settings
}

#[test]
fn only_the_settings_window_receives_custom_shortcut_targets() {
    use crate::contracts::surfaces;
    for caller in [
        surfaces::TOP_BAR,
        surfaces::BOTTOM_BAR,
        surfaces::COMMAND_PANEL,
        "search-panel",
        "",
        "unknown-window",
    ] {
        let visible = settings_for_caller(with_targets(), caller);
        assert_eq!(
            visible.custom_hotkeys.len(),
            2,
            "{caller:?}: bindings stay visible"
        );
        for hotkey in &visible.custom_hotkeys {
            assert!(
                hotkey.target.is_none(),
                "{caller:?}: {} leaked its target",
                hotkey.id
            );
        }
        let text = serde_json::to_string(&visible).unwrap();
        assert!(
            !text.contains("private-folder") && !text.contains("payroll-secret"),
            "{caller:?}"
        );
        assert_eq!(visible.custom_hotkeys[0].binding.0, "Alt+W");
        assert_eq!(
            visible.custom_hotkeys[1].action,
            ShellActionKind::RunQuickCommand
        );
    }
    let own = settings_for_caller(with_targets(), crate::contracts::surfaces::SETTINGS_PANEL);
    assert_eq!(
        own.custom_hotkeys[0].target.as_deref(),
        Some(r"C:\Users\me\private-folder")
    );
    assert_eq!(
        own.custom_hotkeys[1].target.as_deref(),
        Some("payroll-secret")
    );
}

#[test]
fn redaction_does_not_touch_the_automation_switches_or_the_standard_hotkeys() {
    let mut settings = with_targets();
    settings.automation = AutomationSettings {
        allow_mutations: true,
        allow_voice_mutations: true,
    };
    let visible = settings_for_caller(settings.clone(), crate::contracts::surfaces::TOP_BAR);
    assert_eq!(visible.automation, settings.automation);
    assert_eq!(visible.hotkeys, settings.hotkeys);
}

#[path = "settings_feed_tier3_tests.rs"]
mod feed_projection;
