//! `quickCommands.completionSound` setting tests. UNWIRED on purpose. Wire inside `settings.rs`:
//!   `#[cfg(test)] #[path = "settings_completion_sound_tests.rs"] mod completion_sound_tests;`
//! Required: `QuickCommandsSettings.completion_sound` (serde camelCase `completionSound`, string enum ids, default
//! `droplet`, lenient deserialize: unknown id or wrong JSON type becomes droplet; never fails the load).
use super::*;
use serde_json::json;

const IDS: [&str; 7] = [
    "droplet",
    "confirmation-trill",
    "quiet-tick",
    "kalimba-pluck",
    "marimba-fifth",
    "warm-fm-bell",
    "settle",
];

fn with_quick_commands(patch: impl FnOnce(&mut serde_json::Value)) -> ShellSettings {
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    patch(&mut value["quickCommands"]);
    serde_json::from_value(value).expect("settings deserialize leniently")
}

fn sound_json(settings: &ShellSettings) -> serde_json::Value {
    serde_json::to_value(settings).unwrap()["quickCommands"]["completionSound"].clone()
}

#[test]
fn default_is_droplet_and_serializes_under_the_camel_case_key() {
    let json = serde_json::to_value(ShellSettings::default()).unwrap();
    assert_eq!(json["quickCommands"]["completionSound"], "droplet");
}

#[test]
fn each_of_the_seven_ids_round_trips_and_validates() {
    for id in IDS {
        let settings = with_quick_commands(|qc| qc["completionSound"] = json!(id));
        assert_eq!(sound_json(&settings), id);
        let validated = validate_settings(settings).expect(id);
        let again: ShellSettings =
            serde_json::from_value(serde_json::to_value(&validated).unwrap()).unwrap();
        assert_eq!(sound_json(&again), id);
    }
}

#[test]
fn omitted_value_is_valid_and_defaults_to_droplet() {
    let settings = with_quick_commands(|qc| {
        qc.as_object_mut().unwrap().remove("completionSound");
    });
    assert_eq!(sound_json(&settings), "droplet");
    assert!(validate_settings(settings).is_ok());
}

#[test]
fn unknown_or_malformed_values_load_as_droplet_and_do_not_fail_the_load() {
    for bad in [
        json!("nope"),
        json!(""),
        json!("Droplet"),
        json!("../x"),
        json!(42),
        json!(null),
        json!(true),
        json!([]),
        json!({}),
    ] {
        let settings = with_quick_commands(|qc| qc["completionSound"] = bad.clone());
        assert_eq!(sound_json(&settings), "droplet", "{bad}");
        assert!(validate_settings(settings).is_ok(), "{bad}");
    }
}

#[test]
fn choosing_a_sound_leaves_other_quick_command_settings_untouched() {
    let settings = with_quick_commands(|qc| {
        qc["completionSound"] = json!("settle");
        qc["listWidth"] = json!(200);
    });
    let validated = validate_settings(settings).unwrap();
    assert_eq!(validated.quick_commands.list_width, 200);
    assert_eq!(sound_json(&validated), "settle");
}
