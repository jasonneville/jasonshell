//! The state-feed topic inventory: the one table the hub and the ACL tests are built from.
//!
//! `std` only (included by path in `tests/state_feed_acl.rs`). A topic exists here only once the slice that
//! migrates it ships. Window labels are exact (no globs, never a snip window); the three feed commands in
//! `ipc/commands.json` are callable from exactly the union of these windows, and `Hub::subscribe` checks the
//! same table again per topic.

/// Windows that render the Rust-owned UI state (themes, preferences, orders): every shell surface except snip.
const UI_STATE_WINDOWS: &[&str] = &[
    "audio-panel",
    "bottom-bar",
    "calendar-panel",
    "command-panel",
    "context-menu-overlay",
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
];
