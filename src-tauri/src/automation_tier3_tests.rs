//! Tier 3 item 4 (B) RED tests: CLI verb grammar for the shared `ShellAction` registry.
//!
//! UNWIRED on purpose. Wire in `main.rs` (after `mod automation;`):
//!   `#[cfg(test)] #[path = "automation_tier3_tests.rs"] mod automation_tier3_tests;`
//! Required API (contract B): `automation::parse_cli_invocation(&[String]) -> Result<CliInvocation, String>` with
//! `CliInvocation { command: CliCommand, flags: CliFlags }`, `CliCommand::{Help, Shell(ShellAction), Workspace(AutomationAction)}`,
//! `CliFlags { allow_local_automation, json, authenticated, user_present, confirm: Option<String> }`.
//! The legacy `parse_cli_args` / `validate_request` stay for the workspace verbs and keep their existing tests.

use crate::automation::{
    parse_cli_invocation, AutomationActionKind, CliCommand, CliInvocation,
    LOCAL_AUTOMATION_OPT_IN_FLAG,
};
use crate::shell_action::{ShellAction, ShellActionKind};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

const FLAG: &str = LOCAL_AUTOMATION_OPT_IN_FLAG;

fn shell(values: &[&str]) -> Result<ShellAction, String> {
    match parse_cli_invocation(&args(values))?.command {
        CliCommand::Shell(action) => Ok(action),
        other => Err(format!("not a shell action: {other:?}")),
    }
}

fn kind_of(values: &[&str]) -> ShellActionKind {
    shell(values)
        .unwrap_or_else(|e| panic!("{values:?}: {e}"))
        .kind
}

fn target_of(values: &[&str]) -> Option<String> {
    shell(values).unwrap().target
}

// ---------------------------------------------------------------- verb table

#[test]
fn every_documented_verb_parses_to_its_registry_kind() {
    use ShellActionKind::*;
    let cases: &[(&[&str], ShellActionKind, Option<&str>)] = &[
        (&["status"], Status, None),
        (&["quick-commands", "list"], ListQuickCommands, None),
        (&["themes", "list"], ListThemes, None),
        (&["providers"], Providers, None),
        (&["providers", "list"], Providers, None),
        (&["search"], ShowSearch, None),
        (
            &["search", "query", "annual report"],
            SearchQuery,
            Some("annual report"),
        ),
        (&["terminal"], ToggleTerminal, None),
        (&["stack"], ToggleStackBrowser, None),
        (&["quick-commands"], ToggleQuickCommands, None),
        (&["settings"], ShowSettings, None),
        (&["process-manager"], ShowProcessManager, None),
        (&["snip"], StartSnip, None),
        (
            &["quick-command", "run", "build-all"],
            RunQuickCommand,
            Some("build-all"),
        ),
        (
            &["quick-command", "stop", "build-all"],
            StopQuickCommand,
            Some("build-all"),
        ),
        (&["audio", "volume", "35"], SetVolume, Some("35")),
        (&["audio", "mute", "toggle"], SetMute, Some("toggle")),
        (
            &["theme", "set", "tokyo-night"],
            SetTheme,
            Some("tokyo-night"),
        ),
        (&["window", "top-left"], SnapWindow, Some("top-left")),
        (&["speech", "toggle"], ToggleSpeech, None),
        (
            &["stack", "open", r"C:\Users\me\Projects"],
            OpenStack,
            Some(r"C:\Users\me\Projects"),
        ),
        (&["voice"], ToggleVoiceCommand, None),
    ];
    let mut covered = std::collections::BTreeSet::new();
    for (verb, expected, target) in cases {
        let mut argv = verb.to_vec();
        argv.push(FLAG);
        assert_eq!(kind_of(&argv), *expected, "{verb:?}");
        assert_eq!(target_of(&argv).as_deref(), *target, "{verb:?}");
        covered.insert(expected.wire_name());
    }
    // Every registry kind is reachable from the CLI (no orphan, no hidden verb).
    for kind in ShellActionKind::ALL {
        assert!(
            covered.contains(kind.wire_name()),
            "{kind:?} has no CLI verb"
        );
    }
}

#[test]
fn flags_may_appear_anywhere_and_set_the_expected_booleans() {
    let invocation = parse_cli_invocation(&args(&[FLAG, "--json", "status"])).unwrap();
    assert!(invocation.flags.allow_local_automation && invocation.flags.json);
    let invocation = parse_cli_invocation(&args(&["audio", "--json", "mute", FLAG, "on"])).unwrap();
    assert!(invocation.flags.allow_local_automation && invocation.flags.json);
    assert!(matches!(invocation.command, CliCommand::Shell(_)));
    let bare = parse_cli_invocation(&args(&["status"])).unwrap();
    assert!(!bare.flags.allow_local_automation && !bare.flags.json);
    assert!(!bare.flags.authenticated && !bare.flags.user_present);
    assert!(bare.flags.confirm.is_none());
}

#[test]
fn help_parses_without_the_flag_and_is_not_a_shell_action() {
    for form in ["--help", "-h"] {
        let invocation: CliInvocation = parse_cli_invocation(&args(&[form])).unwrap();
        assert!(matches!(invocation.command, CliCommand::Help));
    }
}

#[test]
fn workspace_verbs_still_parse_but_are_never_shell_actions() {
    let activate = parse_cli_invocation(&args(&["workspace", "activate", "main", FLAG])).unwrap();
    match activate.command {
        CliCommand::Workspace(action) => {
            assert_eq!(action.kind, AutomationActionKind::ActivateWorkspace);
        }
        other => panic!("{other:?}"),
    }
    let delete = parse_cli_invocation(&args(&["workspace", "delete", "main", FLAG])).unwrap();
    assert!(matches!(delete.command, CliCommand::Workspace(_)));
}

// ---------------------------------------------------------------- strictness

#[test]
fn unknown_verbs_missing_and_extra_arguments_are_errors() {
    for bad in [
        &["format-disk"][..],
        &["status", "extra"],
        &["quick-commands", "list", "extra"],
        &["quick-commands", "run", "x"],
        &["quick-command"],
        &["quick-command", "run"],
        &["quick-command", "run", "a", "b"],
        &["quick-command", "delete", "a"],
        &["quick-command", "edit", "a"],
        &["audio"],
        &["audio", "volume"],
        &["audio", "volume", "10", "20"],
        &["audio", "mute"],
        &["audio", "device", "x"],
        &["theme", "set"],
        &["theme", "set", "a", "b"],
        &["theme", "delete", "a"],
        &["themes"],
        &["window"],
        &["window", "left", "right"],
        &["window", "close"],
        &["speech"],
        &["speech", "start"],
        &["voice", "now"],
        &["stack", "open"],
        &["stack", "open", r"C:\a", r"C:\b"],
        &["stack", "close"],
        &["search", "query"],
        &["search", "query", "a", "b"],
        &["search", "run", "a"],
        &["settings", "set", "automation.allowMutations", "true"],
        &["settings", "automation", "on"],
        &["automation", "allow"],
        &["allow-mutations"],
        &["hotkey", "add", "Alt+X"],
        &["config", "set", "x", "y"],
        &["exec", "cmd.exe"],
        &["run", "calc"],
    ] {
        let mut argv = bad.to_vec();
        argv.push(FLAG);
        assert!(
            parse_cli_invocation(&args(&argv)).is_err(),
            "{bad:?} must be rejected"
        );
    }
    assert!(parse_cli_invocation(&args(&[])).is_err());
    assert!(parse_cli_invocation(&args(&[FLAG])).is_err());
    assert!(parse_cli_invocation(&args(&[FLAG, "--json"])).is_err());
}

#[test]
fn unknown_flags_are_errors_and_cannot_smuggle_a_command() {
    for bad in [
        "--run",
        "--exec",
        "--allow-mutations",
        "--allow-local-automation=true",
        "--JSON",
        "--json=1",
        "-j",
        "/c",
        "--",
        "-",
    ] {
        assert!(
            parse_cli_invocation(&args(&["status", FLAG, bad])).is_err(),
            "{bad}"
        );
    }
    // A confirm flag needs its value.
    assert!(parse_cli_invocation(&args(&["status", FLAG, "--confirm"])).is_err());
}

#[test]
fn shell_metacharacters_in_targets_are_rejected_not_interpreted() {
    for bad in [
        "a;calc", "a&calc", "a|calc", "a`calc`", "$(calc)", "a%PATH%", "a\"b", "a'b", "../a",
        "a b", "a\nb", "a\0b", "-",
    ] {
        for verb in [
            &["quick-command", "run"][..],
            &["quick-command", "stop"],
            &["theme", "set"],
        ] {
            let mut argv = verb.to_vec();
            argv.push(bad);
            argv.push(FLAG);
            let result = parse_cli_invocation(&args(&argv));
            // `-` and anything starting with '-' is a flag, not a target; the rest fail target validation.
            assert!(result.is_err(), "{verb:?} {bad:?}");
        }
    }
}

#[test]
fn oversize_arguments_are_rejected() {
    let long_id = "x".repeat(65);
    let long_query = "q".repeat(201);
    let long_path = format!(r"C:\{}", "a".repeat(300));
    assert!(parse_cli_invocation(&args(&["quick-command", "run", &long_id, FLAG])).is_err());
    assert!(parse_cli_invocation(&args(&["search", "query", &long_query, FLAG])).is_err());
    assert!(parse_cli_invocation(&args(&["stack", "open", &long_path, FLAG])).is_err());
    assert!(parse_cli_invocation(&args(&["quick-command", "run", &"x".repeat(64), FLAG])).is_ok());
}

#[test]
fn volume_and_mute_and_snap_arguments_are_validated_at_parse_time() {
    for bad in ["101", "-1", "abc", "1.5", "007", "", " 5"] {
        assert!(
            parse_cli_invocation(&args(&["audio", "volume", bad, FLAG])).is_err(),
            "{bad:?}"
        );
    }
    for bad in ["ON", "maybe", "1"] {
        assert!(
            parse_cli_invocation(&args(&["audio", "mute", bad, FLAG])).is_err(),
            "{bad:?}"
        );
    }
    for bad in ["Left", "minimize", "top_left"] {
        assert!(
            parse_cli_invocation(&args(&["window", bad, FLAG])).is_err(),
            "{bad:?}"
        );
    }
    assert!(parse_cli_invocation(&args(&["audio", "volume", "0", FLAG])).is_ok());
    assert!(parse_cli_invocation(&args(&["audio", "volume", "100", FLAG])).is_ok());
}

#[test]
fn directory_arguments_reject_unc_device_and_relative_forms_at_parse_time() {
    for bad in [
        r"\\server\share",
        r"\\?\C:\x",
        r"\\.\pipe\x",
        "relative",
        r"C:\a\..\b",
        r"C:\CON",
    ] {
        assert!(
            parse_cli_invocation(&args(&["stack", "open", bad, FLAG])).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn whitespace_around_arguments_is_trimmed_but_inner_text_is_untouched() {
    assert_eq!(
        target_of(&["search", "query", "  two  words  ", FLAG]).as_deref(),
        Some("two  words")
    );
    assert_eq!(
        target_of(&["quick-command", "run", " build ", FLAG]).as_deref(),
        Some("build")
    );
}
