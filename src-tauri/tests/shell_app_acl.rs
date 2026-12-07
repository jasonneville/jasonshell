//! Actual Tauri ACL resolver + the generated production manifests/capabilities.
//! No Builder, WebviewWindow, custom handler, window activation or shell startup.
//!
//! The matrix is derived from `ipc/commands.json` (the single inventory) and
//! `ipc/windows.json` (core permissions) and resolved by the same `RuntimeAuthority` that
//! gates webview IPC. A command is callable from a window iff the inventory lists it.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

/// Concrete window labels: static labels plus instances of the two dynamic snip globs.
const KNOWN_LABELS: &[&str] = &[
    "audio-panel",
    "bottom-bar",
    "calendar-panel",
    "command-panel",
    "context-menu-overlay",
    "island-panel",
    "network-card",
    "notification-center",
    "process-manager",
    "quick-command-notification",
    "quick-launch-panel",
    "search-panel",
    "settings-panel",
    "snip-overlay-7-m0",
    "snip-overlay-12-m3",
    "snip-preview-7",
    "snip-preview-12",
    "speech-history-panel",
    "speech-indicator",
    "stack-popup",
    "task-gallery",
    "task-preview",
    "terminal-panel",
    "top-bar",
    "tray-panel",
];

/// Labels no capability may ever match.
const UNKNOWN_LABELS: &[&str] = &[
    "unknown",
    "future-panel",
    "not-a-shell-window",
    "snip-overlay",
    "snip-preview",
    "top-bar2",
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

fn commands() -> Vec<Entry> {
    serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses")
}

fn core_permissions() -> BTreeMap<String, Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Window {
        core: Vec<String>,
    }
    let windows: BTreeMap<String, Window> =
        serde_json::from_str(&read("ipc/windows.json")).expect("windows.json parses");
    windows
        .into_iter()
        .map(|(label, window)| (label, window.core))
        .collect()
}

fn label_matches(pattern: &str, label: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => label.starts_with(prefix),
        None => pattern == label,
    }
}

fn manifests_and_capabilities() -> (BTreeMap<String, Manifest>, BTreeMap<String, Capability>) {
    (
        serde_json::from_str(&read("gen/schemas/acl-manifests.json")).unwrap(),
        serde_json::from_str(&read("gen/schemas/capabilities.json")).unwrap(),
    )
}

fn authority() -> (RuntimeAuthority, bool) {
    // SAME generated inputs and SAME Resolved/RuntimeAuthority used by Tauri's webview IPC
    // gate. Do not substitute a hand-authored permission validator.
    let (manifests, capabilities) = manifests_and_capabilities();
    let resolved = Resolved::resolve(&manifests, capabilities, Target::Windows).unwrap();
    let enabled = resolved.has_app_acl;
    (RuntimeAuthority::new(manifests, resolved), enabled)
}

fn allowed(authority: &RuntimeAuthority, command: &str, label: &str) -> bool {
    authority
        .resolve_access(command, label, label, &Origin::Local)
        .is_some()
}

fn remote() -> Origin {
    Origin::Remote {
        url: "https://not-authorized.invalid/".parse().unwrap(),
    }
}

#[test]
fn acl_matrix_allows_a_command_exactly_where_commands_json_lists_the_window() {
    let (authority, enabled) = authority();
    assert!(enabled, "app ACL enforcement must stay enabled");
    let commands = commands();
    assert!(commands.len() > 100, "inventory unexpectedly shrank");
    let mut wrong = Vec::new();
    for command in &commands {
        for label in KNOWN_LABELS {
            let expected = command
                .windows
                .iter()
                .any(|pattern| label_matches(pattern, label));
            if allowed(&authority, &command.name, label) != expected {
                wrong.push(format!("{label} -> {} expected {expected}", command.name));
            }
        }
    }
    assert!(wrong.is_empty(), "ACL matrix drift:\n{}", wrong.join("\n"));
}

#[test]
fn unknown_and_future_labels_never_resolve_any_command() {
    let (authority, _) = authority();
    for command in commands() {
        for label in UNKNOWN_LABELS {
            assert!(
                !allowed(&authority, &command.name, label),
                "{label} gained {}",
                command.name
            );
        }
    }
}

#[test]
fn remote_origins_are_denied_for_every_command_and_label() {
    let (authority, _) = authority();
    let remote = remote();
    for command in commands() {
        for label in KNOWN_LABELS {
            assert!(
                authority
                    .resolve_access(&command.name, label, label, &remote)
                    .is_none(),
                "remote origin gained {label} -> {}",
                command.name
            );
        }
    }
}

#[test]
fn commands_without_a_window_grant_resolve_for_nobody() {
    let (authority, _) = authority();
    let ungranted: Vec<_> = commands()
        .into_iter()
        .filter(|command| command.windows.is_empty())
        .collect();
    assert!(!ungranted.is_empty());
    for command in ungranted {
        for label in KNOWN_LABELS {
            assert!(
                !allowed(&authority, &command.name, label),
                "{label} gained ungranted {}",
                command.name
            );
        }
    }
}

#[test]
fn event_plugin_listen_only_where_windows_json_grants_it_and_emit_is_denied_everywhere() {
    let (authority, _) = authority();
    let core = core_permissions();
    for label in KNOWN_LABELS {
        let listens = core.iter().any(|(pattern, permissions)| {
            label_matches(pattern, label)
                && permissions
                    .iter()
                    .any(|permission| permission == "core:event:allow-listen")
        });
        for command in ["plugin:event|listen", "plugin:event|unlisten"] {
            assert_eq!(
                allowed(&authority, command, label),
                listens,
                "{label} -> {command}"
            );
        }
        for command in ["plugin:event|emit", "plugin:event|emit_to"] {
            assert!(
                !allowed(&authority, command, label),
                "{label} may emit through {command}"
            );
        }
    }
}

#[test]
fn only_the_stack_popup_may_read_window_visibility_and_no_other_core_plugin_resolves() {
    let (authority, _) = authority();
    for label in KNOWN_LABELS {
        assert_eq!(
            allowed(&authority, "plugin:window|is_visible", label),
            *label == "stack-popup",
            "{label} -> plugin:window|is_visible"
        );
        for command in [
            "plugin:window|close",
            "plugin:window|destroy",
            "plugin:window|set_position",
            "plugin:window|set_size",
            "plugin:window|show",
            "plugin:window|hide",
            "plugin:webview|create_webview_window",
            "plugin:webview|webview_close",
            "plugin:webview|set_webview_size",
            "plugin:webview|internal_toggle_devtools",
            "plugin:app|app_hide",
            "plugin:app|version",
            "plugin:path|resolve_directory",
            "plugin:resources|close",
            "plugin:menu|new",
            "plugin:tray|new",
            "plugin:image|new",
        ] {
            assert!(
                !allowed(&authority, command, label),
                "{label} gained default-set permission {command}"
            );
        }
    }
}

#[test]
fn no_capability_uses_core_default_or_an_emit_permission() {
    let (_, capabilities) = manifests_and_capabilities();
    assert!(
        capabilities.len() >= 15,
        "capability inventory unexpectedly shrank"
    );
    for (identifier, capability) in &capabilities {
        let value = serde_json::to_value(capability).unwrap();
        for permission in value["permissions"].as_array().into_iter().flatten() {
            let permission = permission
                .as_str()
                .or_else(|| permission["identifier"].as_str())
                .unwrap_or_default();
            assert!(
                !permission.ends_with(":default") && permission != "core:default",
                "{identifier}: {permission}"
            );
            assert!(!permission.contains("emit"), "{identifier}: {permission}");
            assert!(
                !(permission.contains(':') && permission.contains("deny-")),
                "{identifier}: {permission}"
            );
        }
    }
}

#[test]
fn resolved_app_command_grants_never_use_global_window_or_webview_wildcard() {
    let (manifests, capabilities) = manifests_and_capabilities();
    let resolved = Resolved::resolve(&manifests, capabilities, Target::Windows).unwrap();
    for (command, grants) in resolved.allowed_commands {
        for grant in grants {
            assert!(
                !grant
                    .windows
                    .iter()
                    .chain(&grant.webviews)
                    .any(|pattern| pattern.as_str() == "*"),
                "global grant: {command}"
            );
        }
    }
}

#[test]
fn capabilities_never_use_deny_permissions_for_app_commands() {
    // Tauri deny entries are global across capabilities; a deny- app permission in one
    // capability would revoke the grant everywhere.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("capabilities/generated");
    let mut offenders = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for permission in value["permissions"].as_array().into_iter().flatten() {
            let identifier = permission.as_str().unwrap_or_default();
            if identifier.starts_with("deny-") {
                offenders.push(format!(
                    "{}: {identifier}",
                    path.file_name().unwrap().to_string_lossy()
                ));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "deny- app permissions are global:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn capability_files_match_the_inventory_exactly() {
    // Drift check: build.rs writes these from commands.json + windows.json; a stale or
    // hand-edited file fails here.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("capabilities/generated");
    let core = core_permissions();
    let mut expected: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for command in commands() {
        for label in &command.windows {
            expected
                .entry(label.clone())
                .or_default()
                .insert(format!("allow-{}", command.name.replace('_', "-")));
        }
    }
    for (label, permissions) in &core {
        if !permissions.is_empty() {
            expected
                .entry(label.clone())
                .or_default()
                .extend(permissions.iter().cloned());
        }
    }
    let mut seen = BTreeSet::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let windows: Vec<String> = value["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|window| window.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(windows.len(), 1, "{path:?}: one window per capability");
        let label = &windows[0];
        let permissions: BTreeSet<String> = value["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|permission| permission.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            Some(&permissions),
            expected.get(label),
            "{label}: capability drifted from the inventory"
        );
        seen.insert(label.clone());
    }
    assert_eq!(seen, expected.keys().cloned().collect::<BTreeSet<_>>());
}

#[test]
fn snip_commands_resolve_only_for_their_own_dynamic_windows() {
    let (authority, _) = authority();
    let snip: Vec<_> = commands()
        .into_iter()
        .filter(|command| {
            command
                .windows
                .iter()
                .any(|window| window.starts_with("snip-"))
        })
        .collect();
    assert!(!snip.is_empty());
    for command in snip {
        for label in KNOWN_LABELS
            .iter()
            .filter(|label| !label.starts_with("snip-"))
        {
            let expected = command.windows.iter().any(|window| window == label);
            assert_eq!(
                allowed(&authority, &command.name, label),
                expected,
                "{label} -> {}",
                command.name
            );
        }
    }
}
