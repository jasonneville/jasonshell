//! The state-feed topic inventory: the one table the hub and the ACL tests are built from.
//!
//! `std` only (included by path in `tests/state_feed_acl.rs`). A topic exists here only once the slice that
//! migrates it ships. Window labels in `TOPICS` are exact (no globs, never a snip window); the three feed commands
//! in `ipc/commands.json` are callable from exactly the union of these windows plus the `secondary-bar-*` family,
//! and `Hub::subscribe` checks [`topic_admits_label`] again per topic. The one dynamic family, `secondary-bar-<n>`
//! (PRD-25 / WIN-23 opt-in secondary-monitor task strips), is never listed in `TOPICS`: it is admitted by
//! [`topic_admits_label`] on exactly [`SECONDARY_BAR_TOPICS`], and the hub separately requires the concrete label
//! to be live (`secondary_bars::is_live`).

/// Windows that render the Rust-owned UI state (themes, preferences, orders): every shell surface except snip.
const UI_STATE_WINDOWS: &[&str] = &[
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

const BARS: &[&str] = &["bottom-bar", "top-bar"];

/// `(topic, authorised window labels)`.
pub const TOPICS: &[(&str, &[&str])] = &[
    ("settings", &["bottom-bar", "settings-panel", "top-bar"]),
    ("ui-state", UI_STATE_WINDOWS),
    ("stack-pins", &["top-bar"]),
    ("taskbar-windows", BARS),
    ("taskbar-launchers", BARS),
    ("audio", &["audio-panel"]),
    ("tray-icons", &["tray-panel"]),
    ("quick-command-history", &["command-panel"]),
    ("speech-status", &["speech-indicator", "top-bar"]),
    ("speech-history", &["speech-history-panel"]),
    ("speech-model", &["settings-panel"]),
    ("updater", &["settings-panel"]),
    ("system-status", &["island-panel", "top-bar"]),
    ("media", &["island-panel", "top-bar"]),
    ("virtual-desktops", &["top-bar"]),
    ("notification-center", &["notification-center", "top-bar"]),
    ("audio-peak", &["island-panel", "top-bar"]),
    ("island-glance", &["island-panel", "top-bar"]),
];

/// Topics a `secondary-bar-<n>` window may subscribe to. Nothing privileged (pins, launchers, media, ...).
pub const SECONDARY_BAR_TOPICS: &[&str] = &["taskbar-windows", "ui-state"];

/// `^secondary-bar-[1-9][0-9]{0,5}$`, ASCII only. Inlined here (std only; this file is included by path in tests)
/// and kept identical to `secondary_bars::plan::is_secondary_bar_label`.
fn is_secondary_bar_family_label(label: &str) -> bool {
    let Some(digits) = label.strip_prefix("secondary-bar-") else {
        return false;
    };
    let bytes = digits.as_bytes();
    (1..=6).contains(&bytes.len()) && bytes[0] != b'0' && bytes.iter().all(u8::is_ascii_digit)
}

/// True when `label` may subscribe to `topic`: an exact `TOPICS` window, or a well-formed `secondary-bar-<n>`
/// label on one of [`SECONDARY_BAR_TOPICS`]. Unknown topics admit nothing. Liveness is checked by the caller.
pub fn topic_admits_label(topic: &str, label: &str) -> bool {
    let Some((_, windows)) = TOPICS.iter().find(|(name, _)| *name == topic) else {
        return false;
    };
    windows.contains(&label)
        || (SECONDARY_BAR_TOPICS.contains(&topic) && is_secondary_bar_family_label(label))
}
