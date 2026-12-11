//! Fix #3 (menu dismissal): Rust-side wiring of the seven transient flyouts (source-text level, no Win32).
//! Behaviour lives in `surface_hide_reopen_policy.rs`, `surface_hide/glue_tests.rs`, the component race tests
//! (tests/components/top-bar-launcher-race.test.ts) and tests/browser/specs/notification-bell.spec.mjs.
use std::{fs, path::PathBuf};

fn src(file: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n")
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const FLYOUTS: [(&str, &str, &str); 7] = [
    ("audio_panel.rs", "pub async fn show_audio_panel(", "AUDIO_PANEL_LABEL"),
    ("calendar_panel.rs", "pub async fn show_calendar_panel(", "CALENDAR_PANEL_LABEL"),
    ("tray_panel.rs", "pub async fn show_tray_panel(", "TRAY_PANEL_LABEL"),
    ("notification_center.rs", "pub async fn show_notification_center(", "NOTIFICATION_CENTER_LABEL"),
    ("island_panel.rs", "pub async fn show_island_panel(", "ISLAND_PANEL_LABEL"),
    ("speech_history_panel.rs", "pub async fn show_speech_history_panel(", "SPEECH_HISTORY_PANEL_LABEL"),
    ("command_panel.rs", "pub async fn show_command_panel(", "COMMAND_PANEL_LABEL"),
];

fn body(source: &str, start: &str) -> String {
    let from = source.find(start).unwrap_or_else(|| panic!("missing {start}"));
    let open = from + source[from..].find('{').expect("body");
    let mut depth = 0;
    for (i, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return squash(&source[from..open + i + 1]);
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced {start}");
}

#[test]
fn every_transient_flyout_show_refuses_a_post_blur_reopen_then_closes_the_others_before_opening() {
    for (file, start, label) in FLYOUTS {
        let show = body(&src(file), start);
        let refuse = show.find(&format!("surface_hide::refuse_show(&app_handle, {label})")).unwrap_or_else(|| panic!("{file}: refuse_show"));
        let others = show.find(&format!("close_other_flyouts(&app_handle, {label})")).unwrap_or_else(|| panic!("{file}: close_other_flyouts"));
        assert!(refuse < others, "{file}: a refused show must not close the others");
        let open = ["open_for(", ".show()"].iter().filter_map(|n| show.find(n)).min().unwrap_or_else(|| panic!("{file}: open"));
        assert!(others < open, "{file}: others close before this one opens");
        let refusal = &show[refuse..];
        let closed_at = refusal.to_lowercase().find("closed").unwrap_or_else(|| panic!("{file}: refusal re-emits closed"));
        let ret_at = refusal.find("return Ok(())").unwrap_or_else(|| panic!("{file}: refusal returns Ok"));
        assert!(closed_at < ret_at && ret_at < 500, "{file}: refusal emits closed, then returns Ok(())");
    }
}

#[test]
fn close_other_flyouts_only_touches_the_seven_flyouts_never_persistent_windows() {
    let helper = body(&src("flyouts.rs"), "pub(crate) fn close_other_flyouts(");
    for hide in ["hide_audio_panel_for", "hide_calendar_panel_for", "hide_tray_panel_for", "hide_notification_center_for", "hide_island_panel_for", "hide_speech_history_panel_for", "hide_command_panel_for"] {
        assert!(helper.contains(hide), "{hide}");
    }
    assert!(helper.contains("is_open"));
    for persistent in ["terminal", "settings", "process_manager", "stack_popup", "TERMINAL_PANEL_LABEL", "SETTINGS_PANEL_LABEL", "PROCESS_MANAGER_LABEL"] {
        assert!(!helper.contains(persistent), "{persistent} is an independent window");
    }
}

#[test]
fn blur_dismissals_keep_using_focus_loss_the_refusal_guard_keys_on_it() {
    let main = squash(&src("main.rs"));
    for hide in ["hide_audio_panel_for", "hide_calendar_panel_for", "hide_notification_center_for", "hide_island_panel_for", "hide_speech_history_panel_for", "hide_tray_panel_for"] {
        let at = main.find(&format!("{hide}(")).unwrap_or_else(|| panic!("{hide}"));
        assert!(main[at..at + 120].contains("Reason::FocusLoss"), "{hide} on blur");
    }
}
