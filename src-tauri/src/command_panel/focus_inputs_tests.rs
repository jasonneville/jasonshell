//! Quick Commands declared inputs: `focusInputs` plumbing through the panel request and the reveal target.
//! Pure; no window.
//!
//! Wired in `command_panel.rs` as `#[cfg(all(test, windows))] mod focus_inputs_tests;`.

use super::{saved_command_target, ShowCommandPanelRequest};
use crate::quick_command_notification_queue::RunTarget;
use crate::settings::{QuickCommandEntry, QuickCommandMode, ShellSettings};
use serde_json::json;

#[test]
fn show_request_defaults_focus_inputs_to_false_and_accepts_true() {
    let plain: ShowCommandPanelRequest =
        serde_json::from_str(r#"{"anchorLeft":1.0,"anchorWidth":2.0,"commandId":"build"}"#)
            .unwrap();
    assert!(!plain.focus_inputs);
    let focused: ShowCommandPanelRequest = serde_json::from_str(
        r#"{"anchorLeft":1.0,"anchorWidth":2.0,"commandId":"build","focusInputs":true}"#,
    )
    .unwrap();
    assert!(focused.focus_inputs);
    assert_eq!(focused.command_id.as_deref(), Some("build"));
}

#[test]
fn reveal_target_carries_focus_inputs_and_never_a_run() {
    let mut settings = ShellSettings::default();
    settings.quick_commands.entries = vec![QuickCommandEntry {
        id: "build".into(),
        label: "Build".into(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: Vec::new(),
        commands: vec!["echo hi".into()],
        cwd: None,
        artifact_location: None,
        inputs: Vec::new(),
    }];
    let plain = saved_command_target(&settings, "build", false).unwrap();
    assert_eq!(plain.run_id, "", "a reveal never names a run");
    assert!(!plain.focus_inputs);
    let focused = saved_command_target(&settings, "build", true).unwrap();
    assert!(focused.focus_inputs);
    assert_eq!(focused.command_id, "build");
    assert!(saved_command_target(&settings, "missing", true).is_err());
}

#[test]
fn run_target_serializes_focus_inputs_for_the_panel() {
    let target = RunTarget {
        command_id: "build".into(),
        run_id: String::new(),
        focus_inputs: true,
    };
    assert_eq!(
        serde_json::to_value(&target).unwrap(),
        json!({"commandId": "build", "runId": "", "focusInputs": true})
    );
}
