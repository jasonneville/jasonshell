//! Tier 3 item 7: topic inventory, per-window authorisation and retired-command contract of the state feed
//! (RED until `src-tauri/src/state_feed/topics.rs` and the three feed commands exist).
//!
//! # Contract
//!
//! * `src-tauri/src/state_feed/topics.rs` is `std` only and exports
//!   `pub const TOPICS: &[(&str, &[&str])]` = `(topic, authorised window labels)`, the only inventory the hub is built
//!   from. A topic exists in `TOPICS` only once the slice that migrates it ships; its windows must equal the decided
//!   table below.
//! * `ipc/commands.json` lists `subscribe_state`, `ack_state`, `unsubscribe_state` (module `state_feed`,
//!   `"thread": "main"`, in-memory reason) callable from exactly the union of the topic windows. `build.rs` generates
//!   `allow-subscribe-state` / `allow-ack-state` / `allow-unsubscribe-state` in those capabilities and nowhere else.
//! * Each slice retires its old pull commands from `commands.json` (events are checked in
//!   `tests/components/state-feed-migration.test.ts`, which reads the generated `IPC_EVENTS`).
//! * Tests are named `sliceN_*` so one slice runs alone: `cargo test --test state_feed_acl slice2`.
#[path = "../src/state_feed/topics.rs"]
mod topics;

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::PathBuf};

/// The decided topic table: name -> (slice, windows).
fn decided() -> BTreeMap<&'static str, (u8, Vec<&'static str>)> {
    let ui_state_windows = vec![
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
        "speech-history-panel",
        "speech-indicator",
        "stack-popup",
        "task-gallery",
        "task-preview",
        "terminal-panel",
        "top-bar",
        "tray-panel",
    ];
    BTreeMap::from([
        (
            "settings",
            (1, vec!["bottom-bar", "settings-panel", "top-bar"]),
        ),
        ("ui-state", (1, ui_state_windows)),
        ("stack-pins", (1, vec!["top-bar"])),
        ("taskbar-windows", (2, vec!["bottom-bar", "top-bar"])),
        ("taskbar-launchers", (2, vec!["bottom-bar", "top-bar"])),
        ("audio", (3, vec!["audio-panel"])),
        ("tray-icons", (3, vec!["tray-panel"])),
        ("quick-command-history", (4, vec!["command-panel"])),
        ("speech-status", (4, vec!["speech-indicator", "top-bar"])),
        ("speech-history", (4, vec!["speech-history-panel"])),
        ("speech-model", (4, vec!["settings-panel"])),
        ("updater", (4, vec!["settings-panel"])),
        ("system-status", (5, vec!["island-panel", "top-bar"])),
        ("media", (6, vec!["island-panel", "top-bar"])),
        ("virtual-desktops", (7, vec!["top-bar"])),
        (
            "notification-center",
            (8, vec!["notification-center", "top-bar"]),
        ),
        ("audio-peak", (10, vec!["island-panel", "top-bar"])),
        ("island-glance", (11, vec!["island-panel", "top-bar"])),
    ])
}

/// Never feed topics (reasons in item7-contract.md section 1).
const FORBIDDEN: &[&str] = &[
    "process-list",
    "system-info",
    "terminal-output",
    "search-progress",
    "search-payload",
    "quick-command-run",
    "quick-command-output",
    "quick-command-notification",
    "speech-voice-level",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Capability {
    windows: Vec<String>,
    permissions: Vec<String>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn commands() -> Vec<Entry> {
    serde_json::from_str(&fs::read_to_string(root().join("ipc/commands.json")).unwrap())
        .expect("commands.json parses")
}

fn command(name: &str) -> Option<Entry> {
    commands().into_iter().find(|entry| entry.name == name)
}

fn capability(label: &str) -> Capability {
    let path = root().join(format!("capabilities/generated/{label}.json"));
    serde_json::from_str(
        &fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{label} has no generated capability")),
    )
    .unwrap_or_else(|_| panic!("{label} capability parses"))
}

fn live() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    topics::TOPICS
        .iter()
        .map(|(name, windows)| (*name, windows.iter().copied().collect()))
        .collect()
}

fn union() -> BTreeSet<&'static str> {
    topics::TOPICS
        .iter()
        .flat_map(|(_, windows)| windows.iter().copied())
        .collect()
}

fn assert_slice_present(slice: u8) {
    let live = live();
    for (name, (topic_slice, windows)) in decided() {
        if topic_slice != slice {
            continue;
        }
        let actual = live
            .get(name)
            .unwrap_or_else(|| panic!("slice {slice} topic `{name}` is missing from TOPICS"));
        assert_eq!(
            actual,
            &windows.iter().copied().collect::<BTreeSet<_>>(),
            "`{name}` must be authorised for exactly its decided windows"
        );
    }
}

fn assert_commands_absent(names: &[&str]) {
    let present: Vec<_> = names
        .iter()
        .filter(|name| command(name).is_some())
        .collect();
    assert!(
        present.is_empty(),
        "retired commands still in ipc/commands.json (no dual sources): {present:?}"
    );
}

// ---------------------------------------------------------------- inventory shape (holds for every slice)

#[test]
fn every_topic_present_is_decided_kebab_case_unique_and_authorised_exactly_as_decided() {
    let decided = decided();
    let mut seen = BTreeSet::new();
    for (name, windows) in topics::TOPICS {
        assert!(seen.insert(*name), "duplicate topic {name}");
        assert!(
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !name.starts_with('-')
                && !name.ends_with('-'),
            "`{name}` must be kebab-case"
        );
        let (_, expected) = decided
            .get(name)
            .unwrap_or_else(|| panic!("topic `{name}` is not in the decided inventory"));
        assert_eq!(
            windows.iter().copied().collect::<BTreeSet<_>>(),
            expected.iter().copied().collect::<BTreeSet<_>>(),
            "`{name}` windows differ from the decided table"
        );
        assert!(!windows.is_empty(), "`{name}` has no window");
        let unique: BTreeSet<_> = windows.iter().collect();
        assert_eq!(unique.len(), windows.len(), "`{name}` repeats a window");
        for window in *windows {
            assert!(
                !window.contains('*') && !window.starts_with("snip-"),
                "`{name}` must not authorise globs or snip windows: {window}"
            );
        }
    }
}

#[test]
fn forbidden_topics_never_appear() {
    for (name, _) in topics::TOPICS {
        assert!(
            !FORBIDDEN.contains(name),
            "`{name}` must stay on its own transport (see contract section 1)"
        );
    }
}

#[test]
fn every_authorised_window_is_a_real_surface_that_can_call_the_feed() {
    let known: BTreeSet<String> = commands()
        .into_iter()
        .flat_map(|entry| entry.windows)
        .filter(|window| !window.contains('*'))
        .collect();
    for (name, windows) in topics::TOPICS {
        for window in *windows {
            assert!(
                known.contains(*window),
                "`{name}` authorises `{window}`, which is not a window in ipc/commands.json"
            );
        }
    }
}

// ---------------------------------------------------------------- the three commands

const FEED_COMMANDS: [(&str, &str); 3] = [
    ("subscribe_state", "state_feed::subscribe_state"),
    ("ack_state", "state_feed::ack_state"),
    ("unsubscribe_state", "state_feed::unsubscribe_state"),
];

#[test]
fn slice1_feed_commands_exist_in_memory_on_the_main_thread() {
    for (name, path) in FEED_COMMANDS {
        let entry = command(name).unwrap_or_else(|| panic!("ipc/commands.json must list `{name}`"));
        assert_eq!(entry.path, path);
        assert_eq!(
            entry.thread.as_deref(),
            Some("main"),
            "{name}: in-memory hub call, no I/O"
        );
        assert!(
            entry
                .reason
                .as_deref()
                .is_some_and(|reason| reason.starts_with("in-memory:")),
            "{name} needs the in-memory reason (async-by-default rule)"
        );
    }
}

#[test]
fn slice1_feed_command_acl_is_exactly_the_union_of_topic_windows() {
    let expected = union();
    assert!(
        !expected.is_empty(),
        "TOPICS must not be empty once slice 1 ships"
    );
    for (name, _) in FEED_COMMANDS {
        let entry = command(name).unwrap_or_else(|| panic!("ipc/commands.json must list `{name}`"));
        assert_eq!(
            entry
                .windows
                .iter()
                .map(String::as_str)
                .filter(|window| *window != "secondary-bar-*") // slice 9: family admitted by topic_admits_label
                .collect::<BTreeSet<_>>(),
            expected,
            "{name}: windows must equal the union of the topic windows"
        );
        let mut sorted = entry.windows.clone();
        sorted.sort();
        assert_eq!(entry.windows, sorted, "{name}: keep the inventory sorted");
    }
}

#[test]
fn slice1_generated_capabilities_grant_the_feed_to_exactly_the_union() {
    let allowed = union();
    let every_label: BTreeSet<String> = fs::read_dir(root().join("capabilities/generated"))
        .expect("generated capabilities exist (run the build)")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").map(str::to_owned)
        })
        // slice 9: the family capability (`secondary-bar.json`) is verified in secondary_bars_acl.rs
        .filter(|label| !label.contains('*') && label != "secondary-bar")
        .collect();
    assert!(!every_label.is_empty());
    for label in &every_label {
        let capability = capability(label);
        for permission in [
            "allow-subscribe-state",
            "allow-ack-state",
            "allow-unsubscribe-state",
        ] {
            let has = capability.permissions.iter().any(|p| p == permission);
            assert_eq!(
                has,
                allowed.contains(label.as_str()),
                "{label}: {permission} must be granted iff the window is authorised for a topic"
            );
        }
        if !label.starts_with("snip-") {
            assert_eq!(
                capability.windows,
                vec![label.clone()],
                "{label} capability targets only itself"
            );
        }
    }
}

#[test]
fn slice1_snip_windows_never_hold_the_feed() {
    for (name, _) in FEED_COMMANDS {
        let entry = command(name).unwrap_or_else(|| panic!("ipc/commands.json must list `{name}`"));
        assert!(
            entry
                .windows
                .iter()
                .all(|w| !w.starts_with("snip-") && (!w.contains('*') || w == "secondary-bar-*")),
            "{name} must not be reachable from snip windows or globs"
        );
    }
}

// ---------------------------------------------------------------- slices: topics present, old pulls gone

#[test]
fn slice1_topics_settings_ui_state_stack_pins_exist_and_old_pulls_are_retired() {
    assert_slice_present(1);
    assert_commands_absent(&["load_ui_state", "list_pinned_stack_folders"]);
    let load = command("load_shell_settings")
        .expect("command-panel keeps its quick-command settings read");
    assert_eq!(
        load.windows,
        vec!["command-panel".to_owned()],
        "bar/settings windows follow the `settings` topic; only command-panel (quick commands) still reads"
    );
}

#[test]
fn slice2_topics_taskbar_windows_and_launchers_exist_and_old_pulls_are_retired() {
    assert_slice_present(2);
    assert_commands_absent(&["list_open_task_windows", "list_pinned_taskbar_apps"]);
    let refresh = command("request_taskbar_windows_refresh").expect("refresh request stays");
    for window in ["bottom-bar", "task-gallery", "task-preview"] {
        assert!(
            refresh.windows.iter().any(|w| w == window),
            "request_taskbar_windows_refresh must be callable from {window} (replaces the relayed refresh event)"
        );
    }
}

#[test]
fn slice3_topics_audio_and_tray_icons_exist_and_old_pulls_are_retired() {
    assert_slice_present(3);
    assert_commands_absent(&["get_audio_state", "list_system_tray_icons"]);
}

#[test]
fn slice4_topics_quick_commands_speech_and_updater_exist_and_old_pulls_are_retired() {
    assert_slice_present(4);
    assert_commands_absent(&[
        "get_speech_status",
        "get_speech_history",
        "get_speech_model_status",
        "get_update_status",
        "list_quick_command_history",
    ]);
}

#[test]
fn slice5_topic_system_status_exists_for_the_top_bar_and_the_island_panel_only() {
    assert_slice_present(5);
    assert_eq!(
        live().get("system-status").cloned(),
        Some(BTreeSet::from(["island-panel", "top-bar"])),
        "the status widgets live in the top bar and the island panel shows the CPU/RAM rings; no other window may subscribe"
    );
}

#[test]
fn slice6_topic_media_exists_for_the_top_bar_and_the_island_panel_only() {
    assert_slice_present(6);
    assert_eq!(
        live().get("media").cloned(),
        Some(BTreeSet::from(["island-panel", "top-bar"])),
        "the island pill (top bar) and its panel show now-playing; no other window may subscribe"
    );
}

#[test]
fn slice5_top_bar_can_open_the_process_manager_for_the_cpu_memory_disk_widgets() {
    // One launcher path: the top bar (the reorderable control and the status widgets) is the only caller.
    let entry = command("show_process_manager").expect("show_process_manager stays");
    assert_eq!(
        entry.windows,
        vec!["top-bar"],
        "show_process_manager is top-bar only"
    );
}

// ---------------------------------------------------------------- slice 10: audio peak (island pill waveform)

#[test]
fn slice10_topic_audio_peak_exists_for_the_top_bar_and_the_island_panel_only() {
    assert_eq!(
        live().get("audio-peak").cloned(),
        Some(BTreeSet::from(["island-panel", "top-bar"])),
        "the live waveform lives in the island pill and the D1 island panel strip; no other window may subscribe"
    );
}

// ---------------------------------------------------------------- slice 11: island glance (pill pager)

#[test]
fn slice11_topic_island_glance_exists_for_the_top_bar_and_the_island_panel_only() {
    assert_slice_present(11);
    assert_eq!(
        live().get("island-glance").cloned(),
        Some(BTreeSet::from(["island-panel", "top-bar"])),
        "the pill pager (top bar) and the panel read the shared page + weather glance; no other window may subscribe"
    );
}

#[test]
fn slice11_generated_capabilities_grant_the_feed_commands_to_both_island_windows() {
    for label in ["island-panel", "top-bar"] {
        let held = capability(label).permissions;
        for permission in [
            "allow-subscribe-state",
            "allow-ack-state",
            "allow-unsubscribe-state",
        ] {
            assert!(
                held.iter().any(|p| p.contains(permission)),
                "{label} must hold {permission} to follow island-glance"
            );
        }
    }
}

#[test]
fn slice11_island_glance_never_leaks_to_other_surfaces() {
    let admitted = live().get("island-glance").cloned().unwrap_or_default();
    for label in [
        "bottom-bar",
        "settings-panel",
        "notification-center",
        "search-panel",
        "tray-panel",
        "snip-overlay",
    ] {
        assert!(
            !admitted.contains(label),
            "{label} must not subscribe to island-glance"
        );
    }
}

// ---------------------------------------------------------------- slice 7: virtual desktop awareness (PRD-24)

#[test]
fn slice7_topic_virtual_desktops_exists_for_the_top_bar_only() {
    assert_slice_present(7);
    assert_eq!(
        live().get("virtual-desktops").cloned(),
        Some(BTreeSet::from(["top-bar"])),
        "the desktop indicator lives in the top bar; no other window may subscribe"
    );
}

#[test]
fn slice7_top_bar_alone_can_open_task_view() {
    let entry = command("open_task_view").expect("open_task_view is in ipc/commands.json");
    assert_eq!(
        entry.windows,
        vec!["top-bar"],
        "only the top bar's indicator opens Task View"
    );
    assert_eq!(entry.path, "virtual_desktop::open_task_view");
}

#[test]
fn slice7_generated_capability_grants_open_task_view_to_the_top_bar_only() {
    let top = capability("top-bar");
    assert!(
        top.permissions.iter().any(|p| p == "allow-open-task-view"),
        "top-bar capability must allow open_task_view"
    );
    for window in ["bottom-bar", "settings-panel", "search-panel"] {
        assert!(
            !capability(window)
                .permissions
                .iter()
                .any(|p| p.contains("open-task-view")),
            "{window} must not hold open_task_view"
        );
    }
}

// ---------------------------------------------------------------- slice 8: notification center + Do Not Disturb (PRD-32)

#[test]
fn slice8_topic_notification_center_exists_for_the_bar_and_its_own_flyout_only() {
    assert_slice_present(8);
    assert_eq!(
        live().get("notification-center").cloned(),
        Some(BTreeSet::from(["notification-center", "top-bar"])),
        "the bell badge (top bar) and the flyout list follow the feed; no other window may read notification text"
    );
}

#[test]
fn slice8_notification_text_never_reaches_the_bottom_bar_or_unrelated_panels() {
    let windows = live()
        .get("notification-center")
        .cloned()
        .expect("slice 8 topic");
    for window in [
        "bottom-bar",
        "settings-panel",
        "search-panel",
        "tray-panel",
        "calendar-panel",
        "command-panel",
    ] {
        assert!(
            !windows.contains(window),
            "{window} must not subscribe to notification-center"
        );
    }
}

#[test]
fn slice8_commands_are_authorised_for_exactly_the_decided_windows() {
    for (name, windows) in [
        ("show_notification_center", vec!["top-bar"]),
        (
            "hide_notification_center",
            vec!["notification-center", "top-bar"],
        ),
        ("dismiss_notification", vec!["notification-center"]),
        ("clear_notifications", vec!["notification-center"]),
        ("mark_notifications_read", vec!["notification-center"]),
        ("set_do_not_disturb", vec!["notification-center"]),
    ] {
        let entry =
            command(name).unwrap_or_else(|| panic!("`{name}` is missing from ipc/commands.json"));
        assert_eq!(
            entry.windows, windows,
            "`{name}` windows differ from the decided table"
        );
        assert_eq!(
            entry.path,
            format!("notification_center::{name}"),
            "`{name}` is routed to the notification_center module"
        );
        assert!(entry.thread.is_some(), "`{name}` must declare its thread");
    }
}

#[test]
fn slice8_data_commands_run_async_and_the_inventory_stays_sorted() {
    for name in [
        "dismiss_notification",
        "clear_notifications",
        "mark_notifications_read",
        "set_do_not_disturb",
    ] {
        let entry = command(name).unwrap_or_else(|| panic!("`{name}` missing"));
        assert_eq!(
            entry.thread.as_deref(),
            Some("async"),
            "`{name}` must not block the main thread"
        );
    }
    let names: Vec<String> = commands().into_iter().map(|entry| entry.name).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "commands.json stays sorted");
}

#[test]
fn slice8_feed_commands_are_callable_from_the_notification_center_window() {
    for name in ["subscribe_state", "ack_state", "unsubscribe_state"] {
        let entry = command(name).expect("feed command");
        assert!(
            entry.windows.iter().any(|w| w == "notification-center"),
            "`{name}` must be callable from the notification-center window"
        );
    }
}

#[test]
fn slice8_generated_capabilities_grant_the_commands_to_the_right_windows() {
    let flyout = capability("notification-center");
    assert_eq!(flyout.windows, vec!["notification-center"]);
    for permission in [
        "allow-dismiss-notification",
        "allow-clear-notifications",
        "allow-mark-notifications-read",
        "allow-set-do-not-disturb",
        "allow-hide-notification-center",
        "allow-subscribe-state",
    ] {
        assert!(
            flyout.permissions.iter().any(|p| p.contains(permission)),
            "notification-center capability must allow {permission}"
        );
    }
    assert!(
        !flyout
            .permissions
            .iter()
            .any(|p| p.contains("allow-show-notification-center")),
        "the flyout cannot reopen itself"
    );
    let top = capability("top-bar");
    for permission in [
        "allow-show-notification-center",
        "allow-hide-notification-center",
    ] {
        assert!(
            top.permissions.iter().any(|p| p.contains(permission)),
            "top-bar must allow {permission}"
        );
    }
    for permission in [
        "allow-dismiss-notification",
        "allow-clear-notifications",
        "allow-mark-notifications-read",
        "allow-set-do-not-disturb",
    ] {
        assert!(
            !top.permissions.iter().any(|p| p.contains(permission)),
            "top-bar must not hold {permission}"
        );
    }
    for window in [
        "bottom-bar",
        "settings-panel",
        "calendar-panel",
        "audio-panel",
    ] {
        let held = capability(window).permissions;
        assert!(
            !held
                .iter()
                .any(|p| p.contains("notification") && !p.contains("quick-command")),
            "{window} must hold no notification-center permission: {held:?}"
        );
    }
}

// ---------------------------------------------------------------- green guards: what must NOT move

#[test]
fn commands_of_topics_that_stay_off_the_feed_are_untouched() {
    for (name, window) in [
        ("list_processes", "process-manager"),
        ("get_system_info_snapshot", "process-manager"),
        ("list_taskbar_process_windows", "process-manager"),
        ("attach_stack_terminal_session", "terminal-panel"),
        ("ack_stack_terminal_output", "terminal-panel"),
        (
            "get_quick_command_notification",
            "quick-command-notification",
        ),
        (
            "act_on_quick_command_notification",
            "quick-command-notification",
        ),
        ("get_search_panel_payload", "search-panel"),
    ] {
        let entry =
            command(name).unwrap_or_else(|| panic!("`{name}` must stay (not a feed topic)"));
        assert!(
            entry.windows.iter().any(|w| w == window),
            "`{name}` must stay callable from {window}"
        );
    }
}

#[test]
fn mutating_commands_stay_commands() {
    for name in [
        "save_shell_settings",
        "save_ui_state",
        "migrate_ui_state_if_absent",
        "pin_stack_folder",
        "set_master_volume",
        "set_app_volume",
        "invoke_system_tray_icon",
        "run_quick_command",
        "stop_quick_command",
        "check_for_update",
        "request_taskbar_windows_refresh",
    ] {
        assert!(
            command(name).is_some(),
            "`{name}` is a mutation/action and must stay a command"
        );
    }
}

// ---------------------------------------------------------------- retired events (no dual sources)

/// Every event the feed replaced. Events are specta-registered from `contracts.rs` and surface in the generated
/// `src/ipc/bindings.ts`; neither may still name them, or a surface could keep a second, unordered source.
const RETIRED_EVENTS: &[&str] = &[
    "settings:changed",
    "ui-state:changed",
    "stack-pins:updated",
    "taskbar:windows-snapshot",
    "taskbar:refresh-windows",
    "taskbar:refresh-launchers",
    "speech:status-changed",
    "updater:status-changed",
];

#[test]
fn every_event_the_feed_replaced_is_gone_from_the_event_inventory_and_the_generated_bindings() {
    let contracts = fs::read_to_string(root().join("src/contracts.rs")).expect("contracts.rs");
    // The test module below `#[cfg(test)]` lists the removed names on purpose; the inventory is everything above it.
    let inventory = contracts
        .split("#[cfg(test)]")
        .next()
        .expect("inventory part");
    let bindings =
        fs::read_to_string(root().join("../src/ipc/bindings.ts")).expect("generated bindings");
    for event in RETIRED_EVENTS {
        assert!(
            !inventory.contains(&format!("\"{event}\"")),
            "{event} is still in the Rust event inventory"
        );
        assert!(
            !bindings.contains(&format!("\"{event}\""))
                && !bindings.contains(&format!("'{event}'")),
            "{event} is still in the generated bindings"
        );
    }
}

// ---------------------------------------------------------------- slice 9: secondary-monitor bars (PRD-25 / WIN-23)
//
// Contract: `topics.rs` stays an EXACT table (every test above keeps holding). The dynamic `secondary-bar-<n>` family is
// admitted by a separate std-only function, `pub fn topic_admits_label(topic: &str, label: &str) -> bool`, which is true
// for every exact `TOPICS` window AND for labels matching ^secondary-bar-[1-9][0-9]{0,5}$ on exactly the topics
// `taskbar-windows` and `ui-state` (review: not `settings`, the strip never reads it; inline grammar: this file is
// included by path, std only). Liveness of the concrete label is checked separately by `Hub::subscribe`
// (`secondary_bars::is_live`, see secondary_bars_acl.rs).

const SECONDARY_TOPICS: [&str; 2] = ["taskbar-windows", "ui-state"];

#[test]
fn slice9_family_labels_are_admitted_on_exactly_taskbar_windows_and_ui_state() {
    for (topic, _) in topics::TOPICS {
        let expected = SECONDARY_TOPICS.contains(topic);
        for label in ["secondary-bar-1", "secondary-bar-6", "secondary-bar-999999"] {
            assert_eq!(
                topics::topic_admits_label(topic, label),
                expected,
                "{topic} <- {label}"
            );
        }
    }
}

#[test]
fn slice9_malformed_family_labels_are_never_admitted() {
    for topic in SECONDARY_TOPICS {
        for label in [
            "secondary-bar-0",
            "secondary-bar-01",
            "secondary-bar-1000000",
            "secondary-bar-",
            "secondary-bar",
            "secondary-bar-1x",
            "secondary-bar-1-m0",
            "secondary-bar--1",
            "Secondary-bar-1",
            "secondary-bar-1 ",
            "secondary-bar-\u{0661}",
            "secondary-bar-*",
        ] {
            assert!(
                !topics::topic_admits_label(topic, label),
                "{topic} <- {label:?}"
            );
        }
    }
}

#[test]
fn slice9_exact_windows_keep_their_decided_authorisation_through_the_new_matcher() {
    for (topic, (_, windows)) in decided() {
        if !topics::TOPICS.iter().any(|(name, _)| *name == topic) {
            continue;
        }
        for label in [
            "audio-panel",
            "bottom-bar",
            "settings-panel",
            "top-bar",
            "tray-panel",
            "snip-overlay-7-m0",
            "main",
        ] {
            assert_eq!(
                topics::topic_admits_label(topic, label),
                windows.contains(&label),
                "{topic} <- {label}"
            );
        }
    }
}

#[test]
fn slice9_the_exact_table_never_lists_the_family_and_privileged_topics_stay_closed_to_it() {
    for (topic, windows) in topics::TOPICS {
        assert!(
            !windows.iter().any(|w| w.starts_with("secondary")),
            "{topic} must not list the family in TOPICS"
        );
    }
    for topic in [
        "settings",
        "stack-pins",
        "taskbar-launchers",
        "media",
        "system-status",
        "notification-center",
        "virtual-desktops",
        "speech-status",
        "audio",
        "updater",
    ] {
        assert!(
            !topics::topic_admits_label(topic, "secondary-bar-1"),
            "{topic}"
        );
    }
    assert!(!topics::topic_admits_label(
        "no-such-topic",
        "secondary-bar-1"
    ));
}

#[test]
fn slice9_feed_commands_are_granted_to_the_family_through_commands_json() {
    for name in ["subscribe_state", "ack_state", "unsubscribe_state"] {
        let entry = command(name).unwrap_or_else(|| panic!("{name} missing"));
        assert!(
            entry.windows.iter().any(|w| w == "secondary-bar-*"),
            "{name} must list secondary-bar-*"
        );
    }
}
