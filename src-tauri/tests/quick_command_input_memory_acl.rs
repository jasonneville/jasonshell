//! `get_quick_command_input_memory` returns remembered Quick Command text values to the Quick Commands panel and to
//! nothing else (secrets are never stored, but text values can still be private). Pins the generated ACL, the
//! inventory entry and the generated capability files. Same generated inputs as `process_manager_acl.rs`; no
//! Builder, window or shell.
use std::{collections::BTreeMap, fs, path::PathBuf};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

const COMMAND: &str = "get_quick_command_input_memory";
const PERMISSION: &str = "allow-get-quick-command-input-memory";
const OTHER_LABELS: &[&str] = &[
    "top-bar",
    "bottom-bar",
    "quick-launch-panel",
    "task-gallery",
    "task-preview",
    "search-panel",
    "stack-popup",
    "process-manager",
    "settings-panel",
    "tray-panel",
    "terminal-panel",
    "audio-panel",
    "calendar-panel",
    "speech-history-panel",
    "speech-indicator",
    "context-menu-overlay",
    "quick-command-notification",
    "unknown",
    "future-panel",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative)).unwrap_or_else(|error| panic!("{relative}: {error}"))
}

fn authority() -> RuntimeAuthority {
    let manifests: BTreeMap<String, Manifest> =
        serde_json::from_str(&read("gen/schemas/acl-manifests.json")).unwrap();
    let capabilities: BTreeMap<String, Capability> =
        serde_json::from_str(&read("gen/schemas/capabilities.json")).unwrap();
    let resolved = Resolved::resolve(&manifests, capabilities, Target::Windows).unwrap();
    assert!(resolved.has_app_acl);
    RuntimeAuthority::new(manifests, resolved)
}

#[test]
fn the_inventory_lists_the_command_for_the_command_panel_only() {
    let inventory: Vec<serde_json::Value> =
        serde_json::from_str(&read("ipc/commands.json")).unwrap();
    let entry = inventory
        .iter()
        .find(|entry| entry["name"] == COMMAND)
        .unwrap_or_else(|| panic!("{COMMAND} must be listed in ipc/commands.json"));
    assert_eq!(entry["windows"], serde_json::json!(["command-panel"]));
    assert_eq!(
        entry["path"],
        "quick_commands::get_quick_command_input_memory"
    );
}

#[test]
fn the_generated_acl_grants_the_command_panel_and_refuses_every_other_label_and_remote_origin() {
    let authority = authority();
    assert!(
        authority
            .resolve_access(COMMAND, "command-panel", "command-panel", &Origin::Local)
            .is_some(),
        "command-panel must be granted {COMMAND}"
    );
    for label in OTHER_LABELS {
        assert!(
            authority
                .resolve_access(COMMAND, label, label, &Origin::Local)
                .is_none(),
            "{label} must not hold {COMMAND}"
        );
    }
    let remote = Origin::Remote {
        url: "https://not-authorized.invalid/".parse().unwrap(),
    };
    assert!(authority
        .resolve_access(COMMAND, "command-panel", "command-panel", &remote)
        .is_none());
}

#[test]
fn generated_capability_files_grant_the_permission_to_the_command_panel_only() {
    let permissions = |label: &str| -> Vec<String> {
        let capability: serde_json::Value =
            serde_json::from_str(&read(&format!("capabilities/generated/{label}.json"))).unwrap();
        capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    };
    assert!(permissions("command-panel")
        .iter()
        .any(|id| id == PERMISSION));
    for label in [
        "top-bar",
        "search-panel",
        "bottom-bar",
        "settings-panel",
        "quick-command-notification",
    ] {
        assert!(
            !permissions(label).iter().any(|id| id == PERMISSION),
            "{label} must not hold {PERMISSION}"
        );
    }
}

#[test]
fn the_existing_run_and_input_commands_stay_command_panel_only() {
    let inventory: Vec<serde_json::Value> =
        serde_json::from_str(&read("ipc/commands.json")).unwrap();
    for name in ["run_quick_command", "send_quick_command_input"] {
        let entry = inventory
            .iter()
            .find(|entry| entry["name"] == name)
            .expect(name);
        assert_eq!(
            entry["windows"],
            serde_json::json!(["command-panel"]),
            "{name}"
        );
    }
    let search = inventory
        .iter()
        .find(|entry| entry["name"] == "run_search_quick_command")
        .unwrap();
    assert_eq!(search["windows"], serde_json::json!(["top-bar"]));
}
