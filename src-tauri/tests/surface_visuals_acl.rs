//! Tier 3 item 6: ACL contract of the closing-motion and backdrop commands (data only: no window).
//! `surface_closed_ack` and `get_backdrop_status` are window-scoped and callable from exactly the nine
//! participating panels; no bar, menu, indicator, gallery, preview, Stack or terminal window may call them.
//! `npm run bindings:generate` + `build.rs` then produce `allow-*` permissions in those capability files.
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};

const NOTIFICATION_CENTER: &str = "notification-center";
const ISLAND_PANEL: &str = "island-panel";
const NINE: [&str; 9] = [
    "audio-panel",
    "calendar-panel",
    "command-panel",
    "process-manager",
    "quick-launch-panel",
    "search-panel",
    "settings-panel",
    "speech-history-panel",
    "tray-panel",
];
const OTHERS: [&str; 9] = [
    "top-bar",
    "bottom-bar",
    "context-menu-overlay",
    "speech-indicator",
    "task-gallery",
    "task-preview",
    "stack-popup",
    "terminal-panel",
    "quick-command-notification",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    windows: Vec<String>,
}

#[derive(Deserialize)]
struct Capability {
    permissions: Vec<serde_json::Value>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn entry(name: &str) -> Entry {
    let entries: Vec<Entry> =
        serde_json::from_str(&fs::read_to_string(root().join("ipc/commands.json")).unwrap())
            .expect("commands.json parses");
    entries
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("ipc/commands.json must list `{name}`"))
}

fn permissions(label: &str) -> BTreeSet<String> {
    let path = root().join(format!("capabilities/generated/{label}.json"));
    let capability: Capability = serde_json::from_str(
        &fs::read_to_string(&path).unwrap_or_else(|_| panic!("{label} has no capability")),
    )
    .expect("capability parses");
    capability
        .permissions
        .iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn both_commands_are_callable_from_exactly_the_nine_panels() {
    // The notification-center flyout plays the closing motion but stays opaque (no system backdrop), so it holds
    // `surface_closed_ack` and not `get_backdrop_status`.
    for (name, extra) in [
        (
            "surface_closed_ack",
            vec![NOTIFICATION_CENTER, ISLAND_PANEL],
        ),
        ("get_backdrop_status", vec![]),
    ] {
        let windows: BTreeSet<String> = entry(name).windows.into_iter().collect();
        let expected: BTreeSet<String> = NINE
            .iter()
            .copied()
            .chain(extra)
            .map(str::to_owned)
            .collect();
        assert_eq!(windows, expected, "{name}");
    }
}

#[test]
fn the_notification_center_flyout_plays_the_closing_motion_but_has_no_backdrop() {
    assert!(permissions(NOTIFICATION_CENTER).contains("allow-surface-closed-ack"));
    assert!(!permissions(NOTIFICATION_CENTER).contains("allow-get-backdrop-status"));
}

#[test]
fn the_island_panel_flyout_plays_the_closing_motion_but_has_no_backdrop() {
    assert!(permissions(ISLAND_PANEL).contains("allow-surface-closed-ack"));
    assert!(!permissions(ISLAND_PANEL).contains("allow-get-backdrop-status"));
}

#[test]
fn generated_capabilities_grant_them_to_the_nine_and_to_nobody_else() {
    for (permission, granted) in [
        ("allow-surface-closed-ack", true),
        ("allow-get-backdrop-status", true),
    ] {
        for label in NINE {
            assert_eq!(
                permissions(label).contains(permission),
                granted,
                "{label} {permission}"
            );
        }
        for label in OTHERS {
            assert!(
                !permissions(label).contains(permission),
                "{label} must not hold {permission}"
            );
        }
    }
}
