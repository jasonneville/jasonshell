//! Tier 3 item 2: inventory/ACL contract of the lazy windows (data only: no Builder, no window).
//!
//! Contract added by the lazy-window work (RED until implemented):
//! * command `surface_ready` (module `lazy_windows`, `"thread": "async"`) takes `instance_id: u64`
//!   (wire key `instanceId`; the calling window label is the per-label key, taken from the webview, never
//!   from an argument) and is callable from EXACTLY the lazy labels. Eager windows never perform the
//!   handshake (least privilege). `npm run bindings:generate` + `build.rs` then produce `allow-surface-ready`
//!   in each lazy capability file.
//! * every lazy label keeps its own generated capability (the registry creates windows with the same labels,
//!   so the ACL must already match when a window appears later).
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};

/// Decided in `lazy_windows_policy.rs` (`LAZY_LABELS`); repeated here so this file compiles today.
const LAZY: [&str; 15] = [
    "audio-panel",
    "calendar-panel",
    "command-panel",
    "island-panel",
    "network-card",
    "notification-center",
    "process-manager",
    "quick-launch-panel",
    "settings-panel",
    "speech-history-panel",
    "stack-popup",
    "task-gallery",
    "task-preview",
    "terminal-panel",
    "tray-panel",
];
const EAGER: [&str; 6] = [
    "bottom-bar",
    "context-menu-overlay",
    "quick-command-notification",
    "search-panel",
    "speech-indicator",
    "top-bar",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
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

fn capability(label: &str) -> Capability {
    let path = root().join(format!("capabilities/generated/{label}.json"));
    serde_json::from_str(
        &fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{label} has no generated capability")),
    )
    .unwrap_or_else(|_| panic!("{label} capability parses"))
}

#[test]
fn every_lazy_and_eager_label_has_exactly_its_own_generated_capability() {
    for label in LAZY.iter().chain(EAGER.iter()) {
        let capability = capability(label);
        assert_eq!(
            capability.windows,
            vec![(*label).to_owned()],
            "{label} capability must target only itself"
        );
        assert!(
            !capability.permissions.is_empty(),
            "{label} capability must not be empty"
        );
    }
}

#[test]
fn lazy_and_eager_sets_cover_every_non_snip_window_in_the_inventory() {
    let mut labels: BTreeSet<String> = BTreeSet::new();
    for entry in commands() {
        for window in entry.windows {
            if !window.contains('*') && !window.starts_with("snip-") {
                labels.insert(window);
            }
        }
    }
    let expected: BTreeSet<String> = LAZY
        .iter()
        .chain(EAGER.iter())
        .map(|l| (*l).to_owned())
        .collect();
    assert!(
        labels.is_subset(&expected),
        "an inventory window is neither eager nor lazy: {:?}",
        labels.difference(&expected).collect::<Vec<_>>()
    );
}

#[test]
fn surface_ready_exists_async_and_is_callable_from_exactly_the_lazy_windows() {
    let entries = commands();
    let entry = entries
        .iter()
        .find(|entry| entry.name == "surface_ready")
        .expect("ipc/commands.json must list `surface_ready` (readiness handshake)");
    assert_eq!(entry.path, "lazy_windows::surface_ready");
    assert_eq!(
        entry.thread.as_deref(),
        Some("async"),
        "handshake must not touch the main thread inline"
    );
    let windows: BTreeSet<&str> = entry.windows.iter().map(String::as_str).collect();
    assert_eq!(
        windows,
        LAZY.iter().copied().collect::<BTreeSet<_>>(),
        "exactly the lazy windows, no more"
    );
}

#[test]
fn every_lazy_capability_grants_the_handshake_and_no_eager_one_does() {
    for label in LAZY {
        assert!(
            capability(label)
                .permissions
                .iter()
                .any(|p| p == "allow-surface-ready"),
            "{label} capability lacks allow-surface-ready (run the build to regenerate)"
        );
    }
    for label in EAGER {
        assert!(
            !capability(label)
                .permissions
                .iter()
                .any(|p| p == "allow-surface-ready"),
            "{label} is eager and must not hold the handshake permission"
        );
    }
}

#[test]
fn hide_close_and_query_commands_of_lazy_windows_stay_reachable_from_their_own_window() {
    // Absent-window tolerance moves into the handlers, but the ACL for the close paths must not shrink:
    // a lazy window that exists must still be able to hide itself.
    let entries = commands();
    for (command, label) in [
        ("hide_audio_panel", "audio-panel"),
        ("hide_calendar_panel", "calendar-panel"),
    ] {
        let entry = entries
            .iter()
            .find(|e| e.name == command)
            .unwrap_or_else(|| panic!("{command} missing"));
        assert!(
            entry.windows.iter().any(|w| w == label),
            "{command} must stay callable from {label}"
        );
    }
}
