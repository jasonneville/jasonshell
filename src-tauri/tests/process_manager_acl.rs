//! The Process Manager launcher lives in the top bar (next to the microphone); the bottom bar only owns Quick Launch and
//! tasks. This pins the cross-runtime contract a renderer test cannot reach: the generated ACL grants
//! `show_process_manager` to the top bar only, the native hotkey/automation open request is delivered to the top bar,
//! and the command authorizes and anchors against the top bar. Same generated inputs as `item4_acl.rs`; no Builder,
//! window or shell.
use std::{collections::BTreeMap, fs, path::PathBuf};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

const COMMAND: &str = "show_process_manager";
const PERMISSION: &str = "allow-show-process-manager";
const OTHER_LABELS: &[&str] = &[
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
    "command-panel",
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

/// Source with all whitespace runs collapsed so formatting changes never fail a contract.
fn compact(relative: &str) -> String {
    read(relative)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let from = source
        .find(start)
        .unwrap_or_else(|| panic!("missing {start}"));
    let to = source[from..]
        .find(end)
        .unwrap_or_else(|| panic!("missing {end}"));
    &source[from..from + to]
}

#[test]
fn show_process_manager_is_granted_to_the_top_bar_only() {
    let inventory: Vec<serde_json::Value> =
        serde_json::from_str(&read("ipc/commands.json")).unwrap();
    let entry = inventory
        .iter()
        .find(|entry| entry["name"] == COMMAND)
        .expect("show_process_manager in commands.json");
    assert_eq!(entry["windows"], serde_json::json!(["top-bar"]));

    let authority = authority();
    assert!(
        authority
            .resolve_access(COMMAND, "top-bar", "top-bar", &Origin::Local)
            .is_some(),
        "top-bar must be granted {COMMAND}"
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
        .resolve_access(COMMAND, "top-bar", "top-bar", &remote)
        .is_none());
}

#[test]
fn generated_capability_files_move_the_grant_from_the_bottom_bar_to_the_top_bar() {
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
    assert!(permissions("top-bar").iter().any(|id| id == PERMISSION));
    assert!(!permissions("bottom-bar").iter().any(|id| id == PERMISSION));
    assert!(!permissions("process-manager")
        .iter()
        .any(|id| id == PERMISSION));
}

#[test]
fn the_hotkey_and_automation_open_requests_are_delivered_to_the_top_bar() {
    let hook = read("src/windows_key_hook.rs");
    let arm = between(
        &hook,
        "ConfiguredHotkeyAction::ProcessManager =>",
        "ConfiguredHotkeyAction::Settings =>",
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
    assert!(
        arm.contains("emit_to(tauri::EventTarget::webview_window(crate::contracts::surfaces::TOP_BAR), crate::contracts::events::PROCESS_MANAGER_OPEN_REQUESTED, ())"),
        "{arm}"
    );
    assert!(!arm.contains("BOTTOM_BAR"), "{arm}");

    let executor = read("src/shell_executor.rs");
    let arm = between(
        &executor,
        "ShellActionKind::ShowProcessManager =>",
        "ShellActionKind::StartSnip",
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
    assert!(
        arm.contains("TOP_BAR_LABEL, events::PROCESS_MANAGER_OPEN_REQUESTED"),
        "{arm}"
    );
    assert!(!arm.contains("BOTTOM_BAR_LABEL"), "{arm}");
}

#[test]
fn show_process_manager_authorizes_the_registered_top_bar_instance_not_the_bottom_bar() {
    let source = read("src/process_manager.rs");
    let show = between(
        &source,
        "pub async fn show_process_manager(",
        "/// Trusted native menu dispatcher",
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
    assert!(
        show.contains(
            "window.label() != TOP_BAR_LABEL || !same_registered_instance(&window, TOP_BAR_LABEL)"
        ),
        "{show}"
    );
    assert!(show.contains("IpcError::unauthorized"));
    assert!(
        !source.contains("BOTTOM_BAR_LABEL"),
        "process_manager.rs must no longer depend on the bottom bar"
    );
}

#[test]
fn placement_anchors_under_the_top_bar_on_the_top_bar_monitor() {
    let source = compact("src/process_manager.rs");
    let from = source.find("fn place_and_show(").expect("place_and_show");
    let place = &source[from..from + source[from..].find("pub fn hide_process_manager(").unwrap()];
    assert!(
        place.contains("get_webview_window(TOP_BAR_LABEL)"),
        "{place}"
    );
    assert!(
        !place.contains("bottom_position")
            && !place.contains("bottom_size")
            && !place.contains("bottom_bar"),
        "placement must not read the bottom bar: {place}"
    );
    // Below the bar's bottom edge (never above it) and right aligned to the anchor, clamped into the monitor.
    assert!(
        place.contains("top_position.y + top_size.height as i32")
            || place.contains("bar_bottom = top_y + top_height"),
        "{place}"
    );
    assert!(place.contains(".clamp(min_x, max_x.max(min_x))"), "{place}");
}

#[test]
fn the_bottom_bar_no_longer_ships_the_launcher_module() {
    assert!(
        !root()
            .join("../src/features/bottom-bar/processManagerLauncher.ts")
            .exists(),
        "the launcher moved under src/features/top-bar"
    );
}

#[test]
fn open_and_closed_events_reach_both_the_popup_and_the_top_bar() {
    let source = compact("src/process_manager.rs");
    let count = |needle: &str| source.matches(needle).count();
    // The top bar launcher follows the popup state so a press knows whether it closes or opens.
    assert!(
        source.contains("&[PROCESS_MANAGER_LABEL, TOP_BAR_LABEL], PROCESS_MANAGER_CLOSED_EVENT"),
        "closed event must target the popup and the top bar"
    );
    assert!(
        source.contains("&[PROCESS_MANAGER_LABEL, TOP_BAR_LABEL], PROCESS_MANAGER_OPEN_EVENT"),
        "open event must target the popup and the top bar"
    );
    assert_eq!(count("PROCESS_MANAGER_OPEN_EVENT,"), 1);
}
