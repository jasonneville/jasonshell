//! PRD-25 / WIN-23: ACL + wiring contract of the dynamic `secondary-bar-<n>` window family and the opt-in setting.
//! No Builder, WebviewWindow, window activation or shell startup. Generated manifests/capabilities come from
//! `build.rs`; this file is RED until `ipc/windows.json` + `ipc/commands.json` carry the `secondary-bar-*` family.
//!
//! # Contract
//!
//! * `secondary-bar-*` (glob, like `snip-overlay-*`) is granted exactly the read-only strip commands:
//!   REQUIRED `subscribe_state`, `ack_state`, `unsubscribe_state`, `activate_task_window` (review: no
//!   `run_task_window_action`, the strip never uses it);
//!   OPTIONAL `record_diagnostic`, `surface_ready` (only if the renderer uses them). Nothing else.
//! * `windows.json` `secondary-bar-*` core grants are a subset of `core:event:allow-listen` / `allow-unlisten`.
//! * The glob cannot encode the label grammar, so `ipc/policy.rs` (and `Hub::subscribe`) must additionally require
//!   `secondary_bars::is_secondary_bar_label` AND `secondary_bars::is_live` for any `secondary-bar-*` label.
//! * `settings.rs` `ShellUiSettings.secondary_monitor_bars: bool` is `#[serde(default)]` and defaults to false.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

const FAMILY: &str = "secondary-bar-*";
const CONCRETE: &[&str] = &[
    "secondary-bar-1",
    "secondary-bar-2",
    "secondary-bar-6",
    "secondary-bar-999999",
];
const REQUIRED: &[&str] = &[
    "ack_state",
    "activate_task_window",
    "subscribe_state",
    "unsubscribe_state",
];
const OPTIONAL: &[&str] = &["record_diagnostic", "surface_ready"];
/// Existing commands a read-only secondary strip must never reach (also proves each name still exists).
const MUST_BE_DENIED: &[&str] = &[
    "resize_shell_bar",
    "save_ui_state",
    "migrate_ui_state_if_absent",
    "relay_shell_event",
    "save_shell_settings",
    "save_shell_bar_height",
    "save_shell_bar_lock",
    "load_shell_settings",
    "allocate_task_preview_request_id",
    "show_task_gallery",
    "toggle_stack_popup",
    "show_process_manager",
    "run_task_window_action",
];

#[derive(serde::Deserialize)]
struct Entry {
    name: String,
    windows: Vec<String>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

fn commands() -> Vec<Entry> {
    serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses")
}

fn authority() -> RuntimeAuthority {
    let manifests: BTreeMap<String, Manifest> =
        serde_json::from_str(&read("gen/schemas/acl-manifests.json")).unwrap();
    let capabilities: BTreeMap<String, Capability> =
        serde_json::from_str(&read("gen/schemas/capabilities.json")).unwrap();
    let resolved = Resolved::resolve(&manifests, capabilities, Target::Windows).unwrap();
    RuntimeAuthority::new(manifests, resolved)
}

fn allowed(authority: &RuntimeAuthority, command: &str, label: &str) -> bool {
    authority
        .resolve_access(command, label, label, &Origin::Local)
        .is_some()
}

fn granted(authority: &RuntimeAuthority, label: &str) -> BTreeSet<String> {
    commands()
        .into_iter()
        .filter(|c| allowed(authority, &c.name, label))
        .map(|c| c.name)
        .collect()
}

fn minimal_range() -> (BTreeSet<String>, BTreeSet<String>) {
    let required: BTreeSet<String> = REQUIRED.iter().map(|s| (*s).to_owned()).collect();
    let ceiling = required
        .iter()
        .cloned()
        .chain(OPTIONAL.iter().map(|s| (*s).to_owned()))
        .collect();
    (required, ceiling)
}

// ------------------------------------------------------------------------------------------ inventory

#[test]
fn commands_json_lists_the_family_glob_only_on_the_minimal_commands() {
    let with_family: BTreeSet<String> = commands()
        .into_iter()
        .filter(|c| c.windows.iter().any(|w| w == FAMILY))
        .map(|c| c.name)
        .collect();
    let (required, ceiling) = minimal_range();
    assert!(
        required.is_subset(&with_family),
        "missing: {:?}",
        required.difference(&with_family).collect::<Vec<_>>()
    );
    assert!(
        with_family.is_subset(&ceiling),
        "over-granted: {:?}",
        with_family.difference(&ceiling).collect::<Vec<_>>()
    );
}

#[test]
fn no_command_names_a_concrete_secondary_bar_label_or_a_broader_glob() {
    for command in commands() {
        for window in &command.windows {
            if window.starts_with("secondary") {
                assert_eq!(
                    window, FAMILY,
                    "{}: only the family glob is allowed, got {window}",
                    command.name
                );
            }
        }
    }
}

#[test]
fn windows_json_grants_the_family_only_event_listen_and_unlisten() {
    #[derive(serde::Deserialize)]
    struct Window {
        core: Vec<String>,
    }
    let windows: BTreeMap<String, Window> =
        serde_json::from_str(&read("ipc/windows.json")).unwrap();
    let family = windows
        .get(FAMILY)
        .expect("windows.json must declare secondary-bar-*");
    for permission in &family.core {
        assert!(
            permission == "core:event:allow-listen" || permission == "core:event:allow-unlisten",
            "unexpected core grant {permission}"
        );
    }
    assert!(
        !family.core.iter().any(|p| p.contains("emit")),
        "emit must stay denied"
    );
}

// ------------------------------------------------------------------------------------------ resolved ACL

#[test]
fn concrete_secondary_labels_resolve_exactly_the_minimal_command_set() {
    let authority = authority();
    let (required, ceiling) = minimal_range();
    for label in CONCRETE {
        let got = granted(&authority, label);
        assert!(
            required.is_subset(&got),
            "{label} lacks {:?}",
            required.difference(&got).collect::<Vec<_>>()
        );
        assert!(
            got.is_subset(&ceiling),
            "{label} over-granted {:?}",
            got.difference(&ceiling).collect::<Vec<_>>()
        );
    }
}

#[test]
fn every_concrete_secondary_label_gets_the_identical_grant() {
    let authority = authority();
    let first = granted(&authority, CONCRETE[0]);
    for label in &CONCRETE[1..] {
        assert_eq!(granted(&authority, label), first, "{label}");
    }
}

#[test]
fn read_write_and_chrome_commands_stay_denied_to_secondary_bars() {
    let authority = authority();
    let inventory: BTreeSet<String> = commands().into_iter().map(|c| c.name).collect();
    for command in MUST_BE_DENIED {
        assert!(
            inventory.contains(*command),
            "{command} no longer exists: update MUST_BE_DENIED"
        );
        for label in CONCRETE {
            assert!(
                !allowed(&authority, command, label),
                "{label} reaches {command}"
            );
        }
    }
}

#[test]
fn the_bare_family_name_without_an_id_resolves_nothing() {
    let authority = authority();
    for label in [
        "secondary-bar",
        "secondary-bars-1",
        "secondarybar-1",
        "secondary-baz-1",
    ] {
        for command in commands() {
            assert!(
                !allowed(&authority, &command.name, label),
                "{label} -> {}",
                command.name
            );
        }
    }
}

#[test]
fn event_plugin_listen_is_allowed_and_emit_and_window_plugins_are_denied() {
    let authority = authority();
    for label in CONCRETE {
        assert!(
            allowed(&authority, "plugin:event|listen", label),
            "{label} must listen to theme/preference events"
        );
        assert!(
            allowed(&authority, "plugin:event|unlisten", label),
            "{label} must unlisten"
        );
        for command in [
            "plugin:event|emit",
            "plugin:event|emit_to",
            "plugin:window|close",
            "plugin:window|destroy",
            "plugin:window|hide",
            "plugin:window|show",
            "plugin:window|set_position",
            "plugin:window|set_size",
            "plugin:window|is_visible",
            "plugin:webview|create_webview_window",
            "plugin:app|app_hide",
        ] {
            assert!(!allowed(&authority, command, label), "{label} -> {command}");
        }
    }
}

#[test]
fn existing_bars_and_panels_do_not_gain_any_secondary_only_grant() {
    let authority = authority();
    for label in [
        "bottom-bar",
        "top-bar",
        "settings-panel",
        "snip-overlay-7-m0",
    ] {
        // The family glob must not leak: a command is callable from these windows only if commands.json names them.
        for command in commands() {
            let named = command
                .windows
                .iter()
                .any(|w| w == label || (w.ends_with('*') && label.starts_with(&w[..w.len() - 1])));
            assert_eq!(
                allowed(&authority, &command.name, label),
                named,
                "{label} -> {}",
                command.name
            );
        }
    }
}

// ------------------------------------------------------------------------------------------ generated capability

#[test]
fn generated_capability_for_the_family_matches_the_inventory_exactly() {
    let dir = root().join("capabilities/generated");
    let mut found = None;
    for entry in fs::read_dir(&dir).unwrap() {
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(entry.unwrap().path()).unwrap()).unwrap();
        if value["windows"]
            .as_array()
            .is_some_and(|w| w.iter().any(|x| x == FAMILY))
        {
            found = Some(value);
        }
    }
    let capability = found
        .expect("capabilities/generated has no secondary-bar-* capability (run the build script)");
    assert_eq!(
        capability["windows"].as_array().unwrap().len(),
        1,
        "one window pattern per capability"
    );
    let permissions: BTreeSet<String> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_owned())
        .collect();
    let mut expected: BTreeSet<String> = commands()
        .into_iter()
        .filter(|c| c.windows.iter().any(|w| w == FAMILY))
        .map(|c| format!("allow-{}", c.name.replace('_', "-")))
        .collect();
    expected.extend([
        "core:event:allow-listen".to_owned(),
        "core:event:allow-unlisten".to_owned(),
    ]);
    let core_listed: BTreeSet<String> = permissions
        .iter()
        .filter(|p| p.starts_with("core:"))
        .cloned()
        .collect();
    assert!(core_listed.is_subset(&expected));
    let apps: BTreeSet<_> = permissions
        .iter()
        .filter(|p| !p.starts_with("core:"))
        .cloned()
        .collect();
    let apps_expected: BTreeSet<_> = expected
        .iter()
        .filter(|p| !p.starts_with("core:"))
        .cloned()
        .collect();
    assert_eq!(apps, apps_expected);
    assert!(permissions
        .iter()
        .all(|p| !p.starts_with("deny-") && !p.contains("emit")));
}

// ------------------------------------------------------------------------------------------ live-label wiring

fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn ipc_policy_requires_grammar_and_a_live_registered_label_for_the_family() {
    let policy = squash(&read("src/ipc/policy.rs"));
    assert!(
        policy.contains("is_secondary_bar_label"),
        "policy must validate the label grammar"
    );
    assert!(
        policy.contains("secondary_bars::is_live"),
        "policy must require a live registered bar (concrete unregistered labels are denied)"
    );
}

#[test]
fn state_feed_hub_subscribe_also_requires_a_live_label_for_the_family() {
    let feed = squash(&read("src/state_feed/mod.rs"));
    assert!(
        feed.contains("secondary_bars::is_live"),
        "Hub::subscribe/subscribe_state must re-check liveness"
    );
}

#[test]
fn secondary_bars_module_is_registered_with_its_pure_files() {
    assert!(root().join("src/secondary_bars/plan.rs").is_file());
    assert!(root().join("src/secondary_bars/exec.rs").is_file());
    let main = squash(&read("src/main.rs"));
    assert!(
        main.contains("modsecondary_bars;"),
        "main.rs must declare `mod secondary_bars;`"
    );
}

/// Source without `//` comment lines (a doc may say what is forbidden).
fn code_only(source: &str) -> String {
    source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

#[test]
fn secondary_bars_never_write_work_area_or_hide_explorer_secondary_taskbars() {
    for file in ["src/secondary_bars/plan.rs", "src/secondary_bars/exec.rs"] {
        let source = code_only(&read(file));
        for banned in [
            "SPI_SETWORKAREA",
            "set_work_area",
            "get_work_area",
            "SystemParametersInfo",
            "Shell_SecondaryTrayWnd",
        ] {
            assert!(
                !source.contains(banned),
                "{file} must not use {banned}: secondary bars are ABM-only"
            );
        }
    }
    let ops = root().join("src/secondary_bars/ops.rs");
    if ops.is_file() {
        let source = code_only(&fs::read_to_string(ops).unwrap());
        for banned in [
            "SPI_SETWORKAREA",
            "set_work_area",
            "get_work_area",
            "SystemParametersInfo",
        ] {
            assert!(!source.contains(banned), "ops.rs must not use {banned}");
        }
        assert!(
            !source.contains("ABM_SETAUTOHIDEBAR"),
            "no autohide reservation"
        );
    }
}

// ------------------------------------------------------------------------------------------ settings

fn ui_settings_block(source: &str) -> &str {
    source
        .split("pub struct ShellUiSettings")
        .nth(1)
        .expect("ShellUiSettings struct")
        .split("\n}\n")
        .next()
        .unwrap()
}

#[test]
fn secondary_monitor_bars_is_an_opt_in_bool_with_a_serde_default() {
    let source = read("src/settings.rs");
    let block = ui_settings_block(&source);
    let field = block
        .split("pub secondary_monitor_bars: bool")
        .next()
        .filter(|_| block.contains("pub secondary_monitor_bars: bool"))
        .expect("ShellUiSettings.secondary_monitor_bars: bool is missing");
    let preceding: String = field.lines().rev().take(3).collect::<Vec<_>>().join("\n");
    assert!(
        preceding.contains("#[serde(default)]"),
        "old settings files without the key must load: {preceding}"
    );
}

#[test]
fn the_default_shell_ui_settings_leave_secondary_monitor_bars_off() {
    let source = squash(&read("src/settings.rs"));
    assert!(
        source.contains("secondary_monitor_bars:false"),
        "Default for ShellUiSettings must set secondary_monitor_bars: false"
    );
    assert!(!source.contains("secondary_monitor_bars:true"));
}

#[test]
fn a_committed_save_requests_a_secondary_reconcile() {
    let source = squash(&read("src/settings.rs"));
    assert!(
        source.contains("request_secondary_reconcile"),
        "save_shell_settings must call shell_lifecycle::request_secondary_reconcile() after a committed save"
    );
}

#[test]
fn topics_doc_describes_the_secondary_bar_family_instead_of_claiming_exact_labels_only() {
    let topics = read("src/state_feed/topics.rs");
    assert!(
        topics.contains("secondary-bar"),
        "topics.rs doc/table must describe the secondary-bar-* family"
    );
    assert!(
        !topics.contains("Window labels are exact (no globs, never a snip window)"),
        "the old 'exact labels' doc line is stale once the family matcher exists"
    );
}
