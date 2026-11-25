//! Tier 3 item 3 (R2/R4) RED tests: `search.clipboardHistory` and `search.enabledPlugins` settings.
//!
//! UNWIRED on purpose. Wire inside `settings.rs` (private `validate_settings` is used):
//!   `#[cfg(test)] #[path = "settings_search_tier3_tests.rs"] mod search_tier3_tests;`
//! Required: `SearchSettings { clipboard_history: bool /* default false */, enabled_plugins: Vec<String> /* default empty */ }`
//! (camelCase, `#[serde(default)]`), validated in `validate_settings_with_missing`.

use super::*;
use serde_json::json;

fn settings_with_search(search: serde_json::Value) -> ShellSettings {
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    value["search"] = {
        let mut merged = value["search"].clone();
        for (key, field) in search.as_object().unwrap() {
            merged[key] = field.clone();
        }
        merged
    };
    serde_json::from_value(value).expect("settings deserialize")
}

#[test]
fn clipboard_history_is_off_and_no_plugins_are_enabled_by_default() {
    let settings = ShellSettings::default();
    assert!(!settings.search.clipboard_history);
    assert!(settings.search.enabled_plugins.is_empty());
    let json = serde_json::to_value(&settings).unwrap();
    assert_eq!(json["search"]["clipboardHistory"], false);
    assert_eq!(json["search"]["enabledPlugins"], json!([]));
}

#[test]
fn settings_written_before_these_fields_load_with_the_safe_defaults() {
    let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
    let search = value["search"].as_object_mut().unwrap();
    search.remove("clipboardHistory");
    search.remove("enabledPlugins");
    let settings: ShellSettings = serde_json::from_value(value).unwrap();
    assert!(!settings.search.clipboard_history);
    assert!(settings.search.enabled_plugins.is_empty());
    assert!(validate_settings(settings).is_ok());
}

#[test]
fn the_fields_round_trip_through_json() {
    let settings = settings_with_search(json!({
        "clipboardHistory": true,
        "enabledPlugins": ["my-links", "work.tools"]
    }));
    assert!(settings.search.clipboard_history);
    let validated = validate_settings(settings).unwrap();
    assert_eq!(validated.search.enabled_plugins, ["my-links", "work.tools"]);
    let again: ShellSettings =
        serde_json::from_value(serde_json::to_value(&validated).unwrap()).unwrap();
    assert_eq!(again.search, validated.search);
}

#[test]
fn enabling_clipboard_history_is_accepted_and_does_not_touch_other_search_settings() {
    let mut settings = ShellSettings::default();
    settings.search.result_limit = 40;
    settings.search.clipboard_history = true;
    let validated = validate_settings(settings).unwrap();
    assert!(validated.search.clipboard_history);
    assert_eq!(validated.search.result_limit, 40);
}

#[test]
fn enabled_plugin_ids_are_deduplicated_keeping_first_order() {
    let settings = settings_with_search(json!({
        "enabledPlugins": ["b-plugin", "a-plugin", "b-plugin", "a-plugin"]
    }));
    let validated = validate_settings(settings).unwrap();
    assert_eq!(validated.search.enabled_plugins, ["b-plugin", "a-plugin"]);
}

#[test]
fn invalid_plugin_ids_are_rejected() {
    let long = r"ab".repeat(65);
    for bad in [
        "",
        "UPPER",
        "has space",
        "-leading",
        "../x",
        "a/b",
        r"a\b",
        long.as_str(),
    ] {
        let settings = settings_with_search(json!({ "enabledPlugins": [bad] }));
        assert!(validate_settings(settings).is_err(), "{bad:?}");
    }
}

#[test]
fn at_most_64_plugins_can_be_enabled() {
    let ids = |count: usize| -> Vec<String> { (0..count).map(|i| format!("plugin-{i}")).collect() };
    let ok = settings_with_search(json!({ "enabledPlugins": ids(64) }));
    assert_eq!(
        validate_settings(ok).unwrap().search.enabled_plugins.len(),
        64
    );
    let too_many = settings_with_search(json!({ "enabledPlugins": ids(65) }));
    assert!(validate_settings(too_many).is_err());
}

#[test]
fn the_search_settings_contract_has_no_other_new_keys() {
    let json = serde_json::to_value(ShellSettings::default()).unwrap();
    let mut keys: Vec<_> = json["search"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "clipboardHistory",
            "enabledPlugins",
            "everything",
            "resultLimit",
            "webEngine"
        ]
    );
}
