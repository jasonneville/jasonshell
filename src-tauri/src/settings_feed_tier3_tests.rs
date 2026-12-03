//! Tier 3 item 7: the `settings` state feed projects the committed settings per window label
//! (`settings_for_caller`), at send time. Quick Commands (programs, arguments, working directories, run
//! history) reach the command panel alone; custom shortcut targets (folders, ids) reach the Settings window
//! alone; everything else is the same for every subscriber. The projection matches the label exactly: a name
//! that merely starts like an authorised window is an outsider.
//!
//! Wired from `settings_automation_tier3_tests.rs` (a test-only child of `settings`, so the private
//! `settings_for_caller` is reachable): `#[path = "settings_feed_tier3_tests.rs"] mod feed_projection;`

use crate::contracts::surfaces;
use crate::custom_hotkeys::CustomHotkey;
use crate::settings::*;
use crate::shell_action::ShellActionKind;

const SECRET_PROGRAM: &str = r"C:\payroll\export-secrets.exe";
const SECRET_ARG: &str = "--token=hunter2";
const SECRET_TARGET: &str = r"C:\Users\me\private-folder";
const INPUT_DEFAULT: &str = "remembered-internal-default";

fn with_private_data() -> ShellSettings {
    let mut settings = ShellSettings::default();
    settings.quick_commands.entries = vec![QuickCommandEntry {
        id: "payroll".into(),
        label: "Payroll export".into(),
        mode: QuickCommandMode::Direct,
        target_path: SECRET_PROGRAM.into(),
        args: vec![SECRET_ARG.into()],
        commands: vec![],
        cwd: Some(r"C:\payroll".into()),
        artifact_location: None,
        inputs: vec![QuickCommandInput::Text {
            name: "env_name".into(),
            label: "Environment".into(),
            required: false,
            max_length: None,
            default: Some(INPUT_DEFAULT.into()),
        }],
    }];
    settings.custom_hotkeys = vec![CustomHotkey {
        id: "open-work".into(),
        binding: CanonicalHotkeyBinding("Alt+W".into()),
        action: ShellActionKind::OpenStack,
        target: Some(SECRET_TARGET.into()),
    }];
    settings
}

fn text(settings: &ShellSettings) -> String {
    serde_json::to_string(settings).expect("settings serialize")
}

#[test]
fn quick_commands_reach_the_command_panel_alone() {
    for label in surfaces::ALL.iter().copied().chain(["", "unknown-window"]) {
        let visible = settings_for_caller(with_private_data(), label);
        let json = text(&visible);
        if label == surfaces::COMMAND_PANEL {
            assert_eq!(visible.quick_commands.entries.len(), 1, "{label}");
            assert!(json.contains("export-secrets"), "{label}");
        } else {
            assert_eq!(
                visible.quick_commands,
                QuickCommandsSettings::default(),
                "{label:?} must receive no Quick Commands"
            );
            for secret in ["payroll", "hunter2", "export-secrets"] {
                assert!(!json.contains(secret), "{label:?} leaked {secret}");
            }
        }
    }
}

#[test]
fn custom_shortcut_targets_reach_the_settings_window_alone_and_never_the_command_panel() {
    for label in surfaces::ALL.iter().copied().chain(["", "unknown-window"]) {
        let visible = settings_for_caller(with_private_data(), label);
        assert_eq!(
            visible.custom_hotkeys.len(),
            1,
            "{label:?}: the binding itself stays visible"
        );
        let target = visible.custom_hotkeys[0].target.as_deref();
        if label == surfaces::SETTINGS_PANEL {
            assert_eq!(target, Some(SECRET_TARGET));
        } else {
            assert_eq!(target, None, "{label:?} must not receive a shortcut target");
            assert!(!text(&visible).contains("private-folder"), "{label:?}");
        }
    }
}

#[test]
fn a_label_that_only_shares_a_prefix_or_case_is_an_outsider() {
    for label in [
        "command-panel2",
        "command-panel-evil",
        "Command-Panel",
        " command-panel",
        "settings-panel2",
        "SETTINGS-PANEL",
        "settings-panel\0",
    ] {
        let visible = settings_for_caller(with_private_data(), label);
        assert_eq!(
            visible.quick_commands,
            QuickCommandsSettings::default(),
            "{label:?}"
        );
        assert_eq!(visible.custom_hotkeys[0].target, None, "{label:?}");
    }
}

#[test]
fn the_projection_only_removes_those_two_things_and_never_mutates_the_input() {
    let original = with_private_data();
    let mut redacted_view = serde_json::to_value(&original).unwrap();
    redacted_view["quickCommands"] =
        serde_json::to_value(QuickCommandsSettings::default()).unwrap();
    redacted_view["customHotkeys"][0]["target"] = serde_json::Value::Null;

    // A bar sees the committed document minus Quick Commands and shortcut targets: nothing else differs.
    let bar = settings_for_caller(original.clone(), surfaces::TOP_BAR);
    assert_eq!(serde_json::to_value(&bar).unwrap(), redacted_view);
    // The caller keeps ownership of the committed value: projection works on a copy.
    assert_eq!(original, with_private_data());
}

#[test]
fn quick_command_input_defaults_reach_the_command_panel_alone() {
    for label in surfaces::ALL
        .iter()
        .copied()
        .chain(["", "unknown-window", "command-panel2"])
    {
        let visible = settings_for_caller(with_private_data(), label);
        let json = text(&visible);
        if label == surfaces::COMMAND_PANEL {
            assert!(
                json.contains(INPUT_DEFAULT),
                "command panel owns input defaults"
            );
            assert_eq!(visible.quick_commands.entries[0].inputs.len(), 1);
        } else {
            assert!(
                !json.contains(INPUT_DEFAULT),
                "{label:?} leaked an input default"
            );
            assert!(!json.contains("env_name"), "{label:?} leaked an input name");
            assert!(visible.quick_commands.entries.is_empty(), "{label:?}");
        }
    }
}

fn block_entry_with(commands: &[&str], inputs: Vec<QuickCommandInput>) -> QuickCommandEntry {
    QuickCommandEntry {
        id: "qc".into(),
        label: "QC".into(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: vec![],
        commands: commands.iter().map(|c| c.to_string()).collect(),
        cwd: None,
        artifact_location: None,
        inputs,
    }
}

#[test]
fn legacy_brace_blocks_still_load_while_the_same_text_with_inputs_fails_the_settings_validation() {
    // D1: a pre-existing block with `{exit}` and no inputs must not become a whole-file load failure.
    let mut legacy = QuickCommandsSettings::default();
    legacy.entries = vec![block_entry_with(&["if ($x) {exit}"], vec![])];
    validate_quick_commands_settings(legacy).expect("legacy brace block loads");

    let mut with_inputs = QuickCommandsSettings::default();
    with_inputs.entries = vec![block_entry_with(
        &["if ($x) {exit}"],
        vec![QuickCommandInput::Text {
            name: "tag".into(),
            label: "Tag".into(),
            required: false,
            max_length: None,
            default: None,
        }],
    )];
    let error = validate_quick_commands_settings(with_inputs).expect_err("unknown placeholder");
    assert!(
        error.to_lowercase().contains("unknown placeholder"),
        "{error}"
    );
}
