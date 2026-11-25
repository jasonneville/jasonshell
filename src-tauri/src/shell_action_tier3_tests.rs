//! Tier 3 item 4 (A) RED tests: the one `ShellAction` registry shared by the CLI, user-set hotkeys and voice control.
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod shell_action;`
//!   `mod theme_catalog;`
//!   `#[cfg(test)] #[path = "shell_action_tier3_tests.rs"] mod shell_action_tier3_tests;`
//! Contract: item4-contract.md section A. Everything here is pure (no Tauri, no Win32); the directory tests use the
//! real file system under the OS temp directory only.

use crate::shell_action::{
    audit_line, authorize, hotkey_bindable_kinds, resolve_existing_directory,
    validate_directory_text, ActionLevel, AuditOutcome, AutomationPolicy, Denial, GateDenial,
    Invoker, ListEntry, MutationGate, ShellAction, ShellActionKind, StatusData, ThemeEntry,
    MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW,
};
use std::time::{Duration, Instant};

fn kinds_at(level: ActionLevel) -> Vec<ShellActionKind> {
    ShellActionKind::ALL
        .iter()
        .copied()
        .filter(|kind| kind.level() == level)
        .collect()
}

const OFF: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: false,
};
const CLI_ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: true,
    allow_voice_mutations: false,
};
const VOICE_ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: true,
};

// ---------------------------------------------------------------- registry shape

#[test]
fn the_registry_lists_every_kind_once_with_stable_camel_case_wire_names() {
    assert_eq!(ShellActionKind::ALL.len(), 21);
    let mut seen = std::collections::BTreeSet::new();
    for kind in ShellActionKind::ALL {
        let wire = kind.wire_name();
        assert!(seen.insert(wire), "duplicate wire name {wire}");
        assert_eq!(
            serde_json::to_value(kind).unwrap(),
            serde_json::json!(wire),
            "serde and wire_name must agree"
        );
        assert_eq!(ShellActionKind::from_wire(wire), Some(kind));
    }
    assert_eq!(ShellActionKind::from_wire("workspaceActivate"), None);
    assert_eq!(ShellActionKind::from_wire("deleteWorkspace"), None);
    assert_eq!(ShellActionKind::from_wire("RunQuickCommand"), None);
    assert_eq!(ShellActionKind::from_wire(""), None);
}

#[test]
fn levels_are_exactly_the_documented_partition() {
    use ShellActionKind::*;
    let mut read_only = kinds_at(ActionLevel::ReadOnly);
    read_only.sort_by_key(|k| k.wire_name());
    assert_eq!(
        read_only,
        vec![ListQuickCommands, ListThemes, Providers, Status]
    );

    let mut ui = kinds_at(ActionLevel::Ui);
    ui.sort_by_key(|k| k.wire_name());
    let mut expected_ui = vec![
        SearchQuery,
        ShowProcessManager,
        ShowSearch,
        ShowSettings,
        StartSnip,
        ToggleQuickCommands,
        ToggleStackBrowser,
        ToggleTerminal,
    ];
    expected_ui.sort_by_key(|k| k.wire_name());
    assert_eq!(ui, expected_ui);

    let mut mutating = kinds_at(ActionLevel::Mutating);
    mutating.sort_by_key(|k| k.wire_name());
    let mut expected_mutating = vec![
        OpenStack,
        RunQuickCommand,
        SetMute,
        SetTheme,
        SetVolume,
        SnapWindow,
        StopQuickCommand,
        ToggleSpeech,
        ToggleVoiceCommand,
    ];
    expected_mutating.sort_by_key(|k| k.wire_name());
    assert_eq!(mutating, expected_mutating);
    assert_eq!(read_only.len() + ui.len() + mutating.len(), 21);
}

#[test]
fn there_is_no_destructive_or_workspace_or_settings_writing_kind() {
    for kind in ShellActionKind::ALL {
        let name = kind.wire_name().to_ascii_lowercase();
        for forbidden in [
            "workspace",
            "delete",
            "remove",
            "setting",
            "automation",
            "allow",
        ] {
            assert!(
                !name.contains(forbidden),
                "{name} would let automation reach {forbidden}"
            );
        }
    }
}

// ---------------------------------------------------------------- target validation

fn new(kind: ShellActionKind, target: Option<&str>) -> Result<ShellAction, String> {
    ShellAction::new(kind, target)
}

#[test]
fn kinds_without_a_target_reject_one_and_kinds_with_a_target_require_one() {
    use ShellActionKind::*;
    for kind in [
        Status,
        ListQuickCommands,
        ListThemes,
        Providers,
        ShowSearch,
        ToggleTerminal,
        ToggleStackBrowser,
        ToggleQuickCommands,
        ShowSettings,
        ShowProcessManager,
        StartSnip,
        ToggleSpeech,
        ToggleVoiceCommand,
    ] {
        assert!(new(kind, None).is_ok(), "{kind:?}");
        assert!(
            new(kind, Some("x")).is_err(),
            "{kind:?} must not take a target"
        );
    }
    for kind in [
        SearchQuery,
        RunQuickCommand,
        StopQuickCommand,
        SetVolume,
        SetMute,
        SetTheme,
        SnapWindow,
        OpenStack,
    ] {
        assert!(new(kind, None).is_err(), "{kind:?} requires a target");
        assert!(
            new(kind, Some("")).is_err(),
            "{kind:?} rejects an empty target"
        );
        assert!(
            new(kind, Some("   ")).is_err(),
            "{kind:?} rejects a blank target"
        );
    }
}

#[test]
fn quick_command_ids_are_slug_safe_and_bounded() {
    for good in [
        "build",
        "build-all",
        "a1",
        "run_tests",
        "x".repeat(64).as_str(),
    ] {
        assert!(
            new(ShellActionKind::RunQuickCommand, Some(good)).is_ok(),
            "{good}"
        );
        assert!(
            new(ShellActionKind::StopQuickCommand, Some(good)).is_ok(),
            "{good}"
        );
    }
    let too_long = "x".repeat(65);
    for bad in [
        "Build",
        "has space",
        "a;b",
        "a&b",
        "a|b",
        "a`b`",
        "$(calc)",
        "a%20b",
        "a\"b",
        "a'b",
        "../x",
        "a/b",
        r"a\b",
        "a\nb",
        "a\0b",
        "-leading",
        "trailing-",
        "trailing_",
        "caf\u{e9}",
        "\u{ff41}\u{ff42}",
        too_long.as_str(),
    ] {
        assert!(
            new(ShellActionKind::RunQuickCommand, Some(bad)).is_err(),
            "{bad:?} must be rejected"
        );
        assert!(
            new(ShellActionKind::StopQuickCommand, Some(bad)).is_err(),
            "{bad:?} must be rejected for stop"
        );
    }
}

#[test]
fn volume_is_a_canonical_integer_from_0_to_100() {
    for good in ["0", "1", "50", "99", "100"] {
        let action = new(ShellActionKind::SetVolume, Some(good)).unwrap();
        assert_eq!(action.target.as_deref(), Some(good));
    }
    for bad in [
        "101",
        "-1",
        "+5",
        "007",
        "05",
        "1e2",
        "0x10",
        " 50",
        "50 ",
        "50%",
        "5.0",
        "fifty",
        "",
        "1000",
        "\u{665}\u{660}",
        "50\n",
        "99999999999999999999",
    ] {
        assert!(
            new(ShellActionKind::SetVolume, Some(bad)).is_err(),
            "{bad:?} must be rejected"
        );
    }
}

#[test]
fn mute_mode_is_exactly_on_off_or_toggle() {
    for good in ["on", "off", "toggle"] {
        assert!(new(ShellActionKind::SetMute, Some(good)).is_ok(), "{good}");
    }
    for bad in [
        "ON", "Off", "true", "1", "mute", "on;off", "on off", "toggle\n",
    ] {
        assert!(new(ShellActionKind::SetMute, Some(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn snap_names_are_the_sixteen_kebab_case_actions() {
    for good in [
        "left",
        "right",
        "top",
        "bottom",
        "top-left",
        "top-right",
        "bottom-left",
        "bottom-right",
        "left-third",
        "center-third",
        "right-third",
        "left-two-thirds",
        "right-two-thirds",
        "maximize",
        "center",
        "restore",
    ] {
        assert!(
            new(ShellActionKind::SnapWindow, Some(good)).is_ok(),
            "{good}"
        );
    }
    for bad in [
        "Left",
        "topLeft",
        "top_left",
        "minimize",
        "close",
        "full",
        "left right",
        "left;",
        "",
    ] {
        assert!(
            new(ShellActionKind::SnapWindow, Some(bad)).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn theme_ids_are_conservative_text_and_existence_is_decided_by_the_executor() {
    // Saved themes are `custom:<uuid>` (src/lib/themePalette.ts), so the colon is part of the id alphabet.
    for good in [
        "base-dark",
        "tokyo-night",
        "custom-1700000000",
        "a.b_c-d",
        "custom:3f2a9c1e-0000-4000-8000-000000000000",
    ] {
        assert!(new(ShellActionKind::SetTheme, Some(good)).is_ok(), "{good}");
    }
    let long = "t".repeat(161);
    for bad in [
        "has space",
        "a;b",
        "../x",
        "a/b",
        "a\nb",
        "<script>",
        "%41",
        long.as_str(),
    ] {
        assert!(
            new(ShellActionKind::SetTheme, Some(bad)).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn search_query_text_is_bounded_single_line_text() {
    assert!(new(ShellActionKind::SearchQuery, Some("quarterly report")).is_ok());
    assert!(new(ShellActionKind::SearchQuery, Some(&"q".repeat(200))).is_ok());
    assert!(new(ShellActionKind::SearchQuery, Some(&"q".repeat(201))).is_err());
    for bad in ["a\nb", "a\rb", "a\0b", "a\u{7}b", "a\tb"] {
        assert!(
            new(ShellActionKind::SearchQuery, Some(bad)).is_err(),
            "{bad:?}"
        );
    }
    // Metacharacters are inert data here (the query is never executed), so they are allowed.
    assert!(new(ShellActionKind::SearchQuery, Some("a & b | c; $(d)")).is_ok());
}

#[test]
fn directory_text_gate_rejects_unc_device_relative_and_traversal_forms() {
    for good in [r"C:\Users\me\Projects", r"D:\a b\c", r"c:\x"] {
        assert!(validate_directory_text(good).is_ok(), "{good}");
    }
    let long = format!(r"C:\{}", "a".repeat(300));
    for bad in [
        r"\\server\share\dir",
        r"\\?\C:\Windows",
        r"\\.\pipe\x",
        r"\\.\C:",
        r"//server/share",
        "relative\\dir",
        "dir",
        ".",
        "..",
        r"C:dir",
        r"C:",
        r"C:\a\..\b",
        r"C:\a\.\b",
        "C:\\a\nb",
        "C:\\a\0b",
        "C:\\a|b",
        "C:\\a<b",
        "C:\\a>b",
        "C:\\a*b",
        "C:\\a?b",
        "C:\\a\"b",
        r"C:\CON",
        r"C:\a\NUL",
        r"C:\a\aux.txt",
        r"C:\a\COM1",
        r"C:\trailing.",
        "C:\\trailing ",
        "",
        long.as_str(),
    ] {
        assert!(
            validate_directory_text(bad).is_err(),
            "{bad:?} must be rejected"
        );
        assert!(
            new(ShellActionKind::OpenStack, Some(bad)).is_err(),
            "{bad:?} must be rejected by ShellAction::new"
        );
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "jasonshell-item4-{}-{}-{name}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_existing_directory_resolves_and_a_file_or_missing_path_does_not() {
    let root = scratch("dirs");
    let dir = root.join("real");
    std::fs::create_dir_all(&dir).unwrap();
    let file = root.join("file.txt");
    std::fs::write(&file, b"x").unwrap();

    assert!(resolve_existing_directory(dir.to_str().unwrap()).is_ok());
    assert!(resolve_existing_directory(root.to_str().unwrap()).is_ok());
    let missing = root.join("missing");
    assert!(resolve_existing_directory(missing.to_str().unwrap()).is_err());
    let error = resolve_existing_directory(file.to_str().unwrap()).unwrap_err();
    assert!(error.to_ascii_lowercase().contains("directory"), "{error}");
    // The textual gate runs first: a traversal form never reaches the file system.
    let traversal = format!(r"{}\real\..\file.txt", root.display());
    assert!(resolve_existing_directory(&traversal).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- authorization matrix

#[test]
fn cli_requires_the_explicit_flag_for_every_level() {
    for kind in ShellActionKind::ALL {
        for policy in [OFF, CLI_ON, VOICE_ON] {
            assert_eq!(
                authorize(Invoker::Cli, kind, false, policy),
                Err(Denial::FlagMissing),
                "{kind:?} without --allow-local-automation"
            );
        }
    }
}

#[test]
fn cli_mutations_need_the_flag_and_the_persisted_setting_and_nothing_else_unlocks_them() {
    for kind in kinds_at(ActionLevel::Mutating) {
        assert_eq!(
            authorize(Invoker::Cli, kind, true, OFF),
            Err(Denial::MutationsDisabled),
            "{kind:?}: flag but setting off"
        );
        assert_eq!(
            authorize(Invoker::Cli, kind, true, VOICE_ON),
            Err(Denial::MutationsDisabled),
            "{kind:?}: the voice setting must not unlock the CLI"
        );
        assert_eq!(
            authorize(Invoker::Cli, kind, true, CLI_ON),
            Ok(()),
            "{kind:?}: flag and setting"
        );
        assert_eq!(
            authorize(Invoker::Cli, kind, false, CLI_ON),
            Err(Denial::FlagMissing),
            "{kind:?}: setting but no flag"
        );
    }
}

#[test]
fn cli_read_only_and_ui_kinds_need_only_the_flag() {
    for level in [ActionLevel::ReadOnly, ActionLevel::Ui] {
        for kind in kinds_at(level) {
            assert_eq!(authorize(Invoker::Cli, kind, true, OFF), Ok(()), "{kind:?}");
        }
    }
}

#[test]
fn hotkeys_are_user_present_and_need_no_setting_but_only_bindable_kinds_run() {
    let bindable = hotkey_bindable_kinds();
    for kind in ShellActionKind::ALL {
        let result = authorize(Invoker::Hotkey, kind, false, OFF);
        if bindable.contains(&kind) {
            assert_eq!(result, Ok(()), "{kind:?}");
        } else {
            assert_eq!(result, Err(Denial::NotAllowedForInvoker), "{kind:?}");
        }
    }
}

#[test]
fn the_bindable_set_excludes_read_only_search_text_and_dictation_toggle() {
    use ShellActionKind::*;
    let bindable = hotkey_bindable_kinds();
    for kind in [
        Status,
        ListQuickCommands,
        ListThemes,
        Providers,
        SearchQuery,
        ToggleSpeech,
    ] {
        assert!(!bindable.contains(&kind), "{kind:?}");
    }
    for kind in [
        ShowSearch,
        ToggleTerminal,
        RunQuickCommand,
        StopQuickCommand,
        SetVolume,
        SetMute,
        SetTheme,
        SnapWindow,
        OpenStack,
        ToggleVoiceCommand,
    ] {
        assert!(bindable.contains(&kind), "{kind:?}");
    }
}

#[test]
fn voice_navigation_is_always_allowed_and_voice_mutations_need_their_own_setting() {
    use ShellActionKind::*;
    for kind in [
        ShowSearch,
        ToggleTerminal,
        ToggleStackBrowser,
        ToggleQuickCommands,
        ShowSettings,
        ShowProcessManager,
        StartSnip,
        SearchQuery,
    ] {
        assert_eq!(
            authorize(Invoker::Voice, kind, false, OFF),
            Ok(()),
            "{kind:?}"
        );
    }
    for kind in [
        RunQuickCommand,
        StopQuickCommand,
        SetVolume,
        SetMute,
        SetTheme,
        SnapWindow,
    ] {
        assert_eq!(
            authorize(Invoker::Voice, kind, false, OFF),
            Err(Denial::VoiceMutationsDisabled),
            "{kind:?}"
        );
        assert_eq!(
            authorize(Invoker::Voice, kind, false, CLI_ON),
            Err(Denial::VoiceMutationsDisabled),
            "{kind:?}: the CLI setting must not unlock voice"
        );
        assert_eq!(
            authorize(Invoker::Voice, kind, false, VOICE_ON),
            Ok(()),
            "{kind:?}"
        );
    }
}

#[test]
fn voice_can_never_start_dictation_open_a_path_or_recurse_even_with_the_setting_on() {
    use ShellActionKind::*;
    for kind in [
        ToggleSpeech,
        ToggleVoiceCommand,
        OpenStack,
        Status,
        ListQuickCommands,
        ListThemes,
        Providers,
    ] {
        assert_eq!(
            authorize(Invoker::Voice, kind, false, VOICE_ON),
            Err(Denial::NotAllowedForInvoker),
            "{kind:?}"
        );
    }
}

#[test]
fn denial_codes_are_stable_machine_codes() {
    assert_eq!(Denial::FlagMissing.code(), "flagMissing");
    assert_eq!(Denial::MutationsDisabled.code(), "mutationsDisabled");
    assert_eq!(
        Denial::VoiceMutationsDisabled.code(),
        "voiceMutationsDisabled"
    );
    assert_eq!(Denial::NotAllowedForInvoker.code(), "notAllowedForInvoker");
    assert_eq!(GateDenial::Busy.code(), "busy");
    assert_eq!(
        GateDenial::RateLimited {
            retry_after: Duration::from_secs(1)
        }
        .code(),
        "rateLimited"
    );
}

#[test]
fn the_default_policy_is_everything_off() {
    let policy = AutomationPolicy::default();
    assert!(!policy.allow_mutations);
    assert!(!policy.allow_voice_mutations);
}

// ---------------------------------------------------------------- serialization gate and rate limit

#[test]
fn one_mutation_runs_at_a_time_and_a_dropped_permit_frees_the_slot() {
    let gate = MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW);
    let now = Instant::now();
    let held = gate.admit(Invoker::Cli, now).unwrap();
    assert_eq!(gate.admit(Invoker::Cli, now).err(), Some(GateDenial::Busy));
    assert_eq!(
        gate.admit(Invoker::Voice, now).err(),
        Some(GateDenial::Busy)
    );
    assert_eq!(
        gate.admit(Invoker::Hotkey, now).err(),
        Some(GateDenial::Busy)
    );
    drop(held);
    assert!(gate.admit(Invoker::Cli, now).is_ok());
}

#[test]
fn cli_mutations_are_limited_to_five_per_ten_seconds_with_a_retry_hint() {
    assert_eq!(MUTATION_RATE_LIMIT, 5);
    assert_eq!(MUTATION_RATE_WINDOW, Duration::from_secs(10));
    let gate = MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW);
    let start = Instant::now();
    for i in 0..5 {
        let at = start + Duration::from_millis(i * 100);
        drop(gate.admit(Invoker::Cli, at).expect("within the limit"));
    }
    let at = start + Duration::from_millis(500);
    match gate.admit(Invoker::Cli, at).err() {
        Some(GateDenial::RateLimited { retry_after }) => {
            assert!(retry_after > Duration::ZERO && retry_after <= MUTATION_RATE_WINDOW);
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
    // The window slides: the first slot frees after ten seconds.
    let later = start + MUTATION_RATE_WINDOW + Duration::from_millis(1);
    assert!(gate.admit(Invoker::Cli, later).is_ok());
}

#[test]
fn voice_shares_the_rate_limit_but_hotkeys_only_serialize() {
    let gate = MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW);
    let start = Instant::now();
    for _ in 0..5 {
        drop(gate.admit(Invoker::Voice, start).unwrap());
    }
    assert!(matches!(
        gate.admit(Invoker::Voice, start).err(),
        Some(GateDenial::RateLimited { .. })
    ));
    assert!(matches!(
        gate.admit(Invoker::Cli, start).err(),
        Some(GateDenial::RateLimited { .. })
    ));
    for _ in 0..40 {
        drop(
            gate.admit(Invoker::Hotkey, start)
                .expect("a user pressing a hotkey is never rate limited"),
        );
    }
}

// ---------------------------------------------------------------- audit rule

#[test]
fn the_audit_line_has_verb_invoker_and_outcome_but_never_the_target() {
    let action = new(ShellActionKind::RunQuickCommand, Some("super-secret-id")).unwrap();
    for outcome in [
        AuditOutcome::Accepted,
        AuditOutcome::Rejected("mutationsDisabled"),
        AuditOutcome::Failed("notFound"),
    ] {
        let line = audit_line(Invoker::Cli, &action, &outcome);
        assert!(line.contains("runQuickCommand"), "{line}");
        assert!(line.contains("cli"), "{line}");
        assert!(!line.contains("super-secret-id"), "{line}");
        assert!(!line.contains('\n'), "{line}");
    }
    assert!(audit_line(Invoker::Cli, &action, &AuditOutcome::Accepted).contains("accepted"));
    assert!(audit_line(
        Invoker::Voice,
        &action,
        &AuditOutcome::Rejected("voiceMutationsDisabled")
    )
    .contains("voiceMutationsDisabled"));
    let path = new(ShellActionKind::OpenStack, Some(r"C:\Users\me\private")).unwrap();
    assert!(!audit_line(Invoker::Hotkey, &path, &AuditOutcome::Accepted).contains("private"));
    let query = new(ShellActionKind::SearchQuery, Some("my password is hunter2")).unwrap();
    assert!(!audit_line(Invoker::Voice, &query, &AuditOutcome::Accepted).contains("hunter2"));
}

#[test]
fn only_mutating_kinds_are_audited() {
    for kind in ShellActionKind::ALL {
        assert_eq!(
            kind.audited(),
            kind.level() == ActionLevel::Mutating,
            "{kind:?}"
        );
    }
}

// ---------------------------------------------------------------- read-only output shapes

fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

#[test]
fn status_data_reports_only_coarse_state() {
    let status = StatusData {
        version: "0.1.0".into(),
        forwarding: "wired".into(),
        mutations_enabled: true,
        voice_mutations_enabled: false,
        speech: "idle".into(),
        voice_command: "idle".into(),
    };
    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(
        sorted_keys(&json),
        [
            "forwarding",
            "mutationsEnabled",
            "speech",
            "version",
            "voiceCommand",
            "voiceMutationsEnabled"
        ]
    );
    assert_eq!(json["mutationsEnabled"], true);
}

#[test]
fn list_entries_carry_only_id_and_label() {
    let entry = ListEntry {
        id: "build".into(),
        label: "Build".into(),
    };
    assert_eq!(
        sorted_keys(&serde_json::to_value(&entry).unwrap()),
        ["id", "label"]
    );
    let theme = ThemeEntry {
        id: "base-dark".into(),
        label: "Base Dark".into(),
        custom: false,
    };
    assert_eq!(
        sorted_keys(&serde_json::to_value(&theme).unwrap()),
        ["custom", "id", "label"]
    );
}

// ---------------------------------------------------------------- theme catalog (no drift)

#[test]
fn the_rust_theme_catalog_has_unique_ids_and_the_two_base_themes() {
    let themes = crate::theme_catalog::builtin_themes();
    assert!(themes.len() >= 2);
    let mut ids = std::collections::BTreeSet::new();
    for theme in themes {
        assert!(ids.insert(theme.id.clone()), "duplicate {}", theme.id);
        assert!(!theme.label.trim().is_empty());
        assert!(
            new(ShellActionKind::SetTheme, Some(&theme.id)).is_ok(),
            "{}",
            theme.id
        );
    }
    assert!(ids.contains("base-dark") && ids.contains("base-light"));
}

#[test]
fn a_theme_id_is_known_when_built_in_or_in_the_saved_custom_list_only() {
    use crate::theme_catalog::is_known_theme;
    let custom = vec!["custom-1".to_string(), "mine".to_string()];
    assert!(is_known_theme("base-dark", &custom));
    assert!(is_known_theme("custom-1", &custom));
    assert!(!is_known_theme("custom-2", &custom));
    assert!(!is_known_theme("Base-Dark", &custom));
    assert!(!is_known_theme("", &custom));
    assert!(!is_known_theme("base-dark ", &custom));
}

// ---------------------------------------------------------------- fixed failure texts never echo the argument

#[test]
fn directory_errors_are_fixed_texts_that_never_echo_the_path() {
    let marker = "zz-distinctive-folder-name";
    let root = scratch("echo");
    let missing = root.join(marker);
    let file = root.join(format!("{marker}.txt"));
    std::fs::write(&file, b"x").unwrap();
    let candidates = [
        resolve_existing_directory(missing.to_str().unwrap()).unwrap_err(),
        resolve_existing_directory(file.to_str().unwrap()).unwrap_err(),
        validate_directory_text(&format!(r"\\server\share\{marker}")).unwrap_err(),
        validate_directory_text(&format!(r"C:\a\..\{marker}")).unwrap_err(),
        validate_directory_text(&format!("relative\\{marker}")).unwrap_err(),
        ShellAction::new(ShellActionKind::OpenStack, Some(&format!(r"C:\{marker}|x"))).unwrap_err(),
    ];
    for message in candidates {
        assert!(!message.contains(marker), "{message}");
        assert!(message.chars().count() <= 200, "{message}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn target_errors_for_ids_and_text_do_not_echo_the_argument() {
    for (kind, bad) in [
        (ShellActionKind::RunQuickCommand, "ZZ-secret-marker"),
        (ShellActionKind::StopQuickCommand, "ZZ-secret-marker"),
        (ShellActionKind::SetTheme, "zz secret marker"),
        (ShellActionKind::SetMute, "ZZ-secret-marker"),
        (ShellActionKind::SnapWindow, "ZZ-secret-marker"),
        (ShellActionKind::SetVolume, "ZZ-secret-marker"),
    ] {
        let message = ShellAction::new(kind, Some(bad)).unwrap_err();
        assert!(
            !message.to_ascii_lowercase().contains("secret"),
            "{kind:?}: {message}"
        );
    }
}
