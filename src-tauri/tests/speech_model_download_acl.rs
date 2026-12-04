//! The speech model download commands are Settings-only: resolved by the real Tauri
//! `RuntimeAuthority` from the generated production manifests/capabilities, and listed in the
//! single command inventory (`ipc/commands.json`) for `settings-panel` and nothing else.
use std::{collections::BTreeMap, fs, path::PathBuf};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

const COMMANDS: [&str; 2] = ["download_speech_model", "cancel_speech_model_download"];
const LABELS: &[&str] = &[
    "audio-panel",
    "bottom-bar",
    "calendar-panel",
    "command-panel",
    "context-menu-overlay",
    "notification-center",
    "process-manager",
    "quick-command-notification",
    "quick-launch-panel",
    "search-panel",
    "settings-panel",
    "snip-overlay-7-m0",
    "snip-preview-7",
    "speech-history-panel",
    "speech-indicator",
    "stack-popup",
    "task-gallery",
    "task-preview",
    "terminal-panel",
    "top-bar",
    "tray-panel",
    "unknown",
    "main",
];

#[derive(serde::Deserialize)]
struct Entry {
    name: String,
    windows: Vec<String>,
}

fn read(relative: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)).unwrap()
}

fn authority() -> RuntimeAuthority {
    let manifests: BTreeMap<String, Manifest> =
        serde_json::from_str(&read("gen/schemas/acl-manifests.json")).unwrap();
    let capabilities: BTreeMap<String, Capability> =
        serde_json::from_str(&read("gen/schemas/capabilities.json")).unwrap();
    let resolved = Resolved::resolve(&manifests, capabilities, Target::Windows).unwrap();
    RuntimeAuthority::new(manifests, resolved)
}

fn allowed(authority: &RuntimeAuthority, command: &str, label: &str, origin: &Origin) -> bool {
    authority
        .resolve_access(command, label, label, origin)
        .is_some()
}

#[test]
fn inventory_lists_both_download_commands_for_settings_panel_only() {
    let entries: Vec<Entry> = serde_json::from_str(&read("ipc/commands.json")).unwrap();
    for command in COMMANDS {
        let entry = entries
            .iter()
            .find(|e| e.name == command)
            .unwrap_or_else(|| panic!("{command} missing from ipc/commands.json"));
        assert_eq!(entry.windows, ["settings-panel"], "{command}");
    }
}

#[test]
fn only_settings_panel_resolves_the_download_commands_and_remote_origins_never_do() {
    let authority = authority();
    let remote = Origin::Remote {
        url: "https://not-authorized.invalid/".parse().unwrap(),
    };
    for command in COMMANDS {
        for label in LABELS {
            assert_eq!(
                allowed(&authority, command, label, &Origin::Local),
                *label == "settings-panel",
                "{label} -> {command}"
            );
            assert!(
                !allowed(&authority, command, label, &remote),
                "remote {label} -> {command}"
            );
        }
    }
}
