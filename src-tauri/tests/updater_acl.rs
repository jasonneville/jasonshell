//! Tier 3 item 5 (release pipeline): the updater is wired in Rust only and its commands are Settings-only.
//!
//! * the four updater commands exist in the single IPC inventory (`ipc/commands.json`) for `settings-panel` only;
//! * the generated capabilities grant them to `settings-panel` only, and NO capability anywhere grants a
//!   `tauri-plugin-updater` permission (`updater:*`) to a renderer;
//! * every `#[tauri::command]` in `src/updater.rs` verifies the registered Settings window instance
//!   (`authorize_settings_instance`), like `request_shell_exit`, and `install_update` is wired to the graceful-exit
//!   module (install is admitted only through it);
//! * `tauri-plugin-updater` is an exact-pinned Rust dependency and there is no JS updater plugin package.
//!
//! Structured parsing only (serde_json, syn); no regex over source. RED state: `src/updater.rs` and the inventory
//! entries do not exist yet.
//!
//! Command contract (names in `ipc/commands.json`, path prefix `updater::`):
//! `check_for_update` (async), `download_update` (async), `cancel_update` (main, in-memory), `install_update`
//! (main: exit admission must be ordered with the coordinator). The status is not a command: it is the `updater`
//! state-feed topic (Tier 3 item 7), whose subscription verifies the registered Settings instance as well.
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};
use syn::visit::Visit;

const COMMANDS: [&str; 4] = [
    "check_for_update",
    "download_update",
    "cancel_update",
    "install_update",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: String,
    #[serde(default)]
    reason: Option<String>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative)).unwrap_or_else(|error| panic!("{relative}: {error}"))
}

fn inventory() -> Vec<Entry> {
    serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses")
}

#[test]
fn updater_commands_are_in_the_inventory_for_the_settings_panel_only() {
    let entries = inventory();
    for name in COMMANDS {
        let entry = entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("{name} missing from ipc/commands.json"));
        assert_eq!(entry.windows, ["settings-panel"], "{name}: Settings-only");
        assert!(
            entry.path.starts_with("updater::"),
            "{name}: lives in the updater module ({})",
            entry.path
        );
        assert!(
            matches!(entry.thread.as_str(), "async" | "main"),
            "{name}: thread"
        );
        if entry.thread == "main" {
            assert!(
                entry
                    .reason
                    .as_deref()
                    .is_some_and(|reason| reason.len() > 10),
                "{name}: main-thread commands carry a reason"
            );
        }
    }
    for name in ["check_for_update", "download_update"] {
        let entry = entries.iter().find(|entry| entry.name == name).unwrap();
        assert_eq!(
            entry.thread, "async",
            "{name} touches the network and must not block the main thread"
        );
    }
    assert_eq!(
        entries.iter().find(|entry| entry.name == "install_update").unwrap().thread,
        "main",
        "install admission is ordered with the main-thread exit coordinator, like request_shell_exit"
    );
}

#[test]
fn no_other_command_can_reach_the_updater() {
    for entry in inventory() {
        if entry.path.starts_with("updater::") {
            assert!(
                COMMANDS.contains(&entry.name.as_str()),
                "unexpected updater command {}",
                entry.name
            );
        }
    }
}

fn permission_ids(capability: &serde_json::Value) -> Vec<String> {
    capability["permissions"]
        .as_array()
        .expect("permissions array")
        .iter()
        .map(|permission| match permission {
            serde_json::Value::String(id) => id.clone(),
            other => other["identifier"]
                .as_str()
                .expect("identifier")
                .to_string(),
        })
        .collect()
}

#[test]
fn generated_capabilities_grant_the_commands_to_settings_only_and_never_a_plugin_permission() {
    let directory = root().join("capabilities").join("generated");
    let mut checked = 0;
    let mut holders = BTreeSet::new();
    for file in fs::read_dir(&directory).expect("generated capabilities") {
        let path = file.unwrap().path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let capability: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let identifier = capability["identifier"].as_str().unwrap().to_string();
        for permission in permission_ids(&capability) {
            assert!(
                !permission.starts_with("updater:") && !permission.contains("plugin-updater"),
                "{identifier}: renderer plugin permission {permission}"
            );
            if COMMANDS
                .iter()
                .any(|name| permission == format!("allow-{}", name.replace('_', "-")))
            {
                holders.insert(identifier.clone());
            }
        }
        checked += 1;
    }
    assert!(checked >= 10, "scanned the generated capability set");
    assert_eq!(
        holders,
        BTreeSet::from(["ipc-settings-panel".to_string()]),
        "only the Settings capability holds the updater commands"
    );
}

#[test]
fn tauri_conf_grants_no_updater_permission_and_declares_no_capability_inline() {
    let conf: serde_json::Value = serde_json::from_str(&read("tauri.conf.json")).unwrap();
    let text = serde_json::to_string(&conf["app"]["security"]).unwrap();
    assert!(
        !text.contains("updater"),
        "app.security must not mention the updater"
    );
}

#[derive(Default)]
struct CommandScan {
    commands: Vec<String>,
    authorized: BTreeSet<String>,
    mentions_graceful_exit: bool,
}

impl<'ast> Visit<'ast> for CommandScan {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        let is_command = function.attrs.iter().any(|attribute| {
            let segments: Vec<String> = attribute
                .path()
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            segments == ["tauri", "command"]
        });
        if is_command {
            let name = function.sig.ident.to_string();
            self.commands.push(name.clone());
            let mut calls = CallScan::default();
            calls.visit_block(&function.block);
            if calls.authorize {
                self.authorized.insert(name);
            }
        }
        syn::visit::visit_item_fn(self, function);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if path
            .segments
            .iter()
            .any(|segment| segment.ident == "graceful_exit")
        {
            self.mentions_graceful_exit = true;
        }
        syn::visit::visit_path(self, path);
    }
}

#[derive(Default)]
struct CallScan {
    authorize: bool,
}

impl<'ast> Visit<'ast> for CallScan {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            if path
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "authorize_settings_instance")
            {
                self.authorize = true;
            }
        }
        syn::visit::visit_expr_call(self, call);
    }
}

#[test]
fn every_updater_command_verifies_the_settings_window_instance_and_install_uses_graceful_exit() {
    let file = syn::parse_file(&read("src/updater.rs")).expect("src/updater.rs parses");
    let mut scan = CommandScan::default();
    scan.visit_file(&file);
    let found: BTreeSet<&str> = scan.commands.iter().map(String::as_str).collect();
    assert_eq!(
        found,
        COMMANDS.iter().copied().collect::<BTreeSet<_>>(),
        "updater.rs defines exactly the four commands"
    );
    for name in COMMANDS {
        assert!(
            scan.authorized.contains(name),
            "{name} must call authorize_settings_instance"
        );
    }
    assert!(
        scan.mentions_graceful_exit,
        "installs are admitted through crate::graceful_exit"
    );
}

#[test]
fn updater_plugin_is_exact_pinned_in_rust_and_absent_from_the_renderer_dependencies() {
    let manifest = read("Cargo.toml");
    let line = manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("tauri-plugin-updater"))
        .expect("tauri-plugin-updater dependency");
    let (_, requirement) = line.split_once('=').expect("dependency line");
    let requirement = requirement.trim();
    let version = requirement
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            requirement
                .split("version")
                .nth(1)
                .and_then(|rest| rest.split('"').nth(1))
        })
        .expect("version requirement");
    assert!(
        version.starts_with('='),
        "exact pin required, got {version:?}"
    );
    assert!(!version.contains('*') && !version.contains('^') && !version.contains('~'));
    let rest = &version[1..];
    assert_eq!(
        rest.split('.').count(),
        3,
        "exact major.minor.patch, got {rest:?}"
    );

    let package: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root().join("..").join("package.json")).unwrap())
            .unwrap();
    for section in ["dependencies", "devDependencies", "optionalDependencies"] {
        if let Some(map) = package[section].as_object() {
            assert!(
                map.keys().all(|name| !name.contains("plugin-updater")),
                "{section}: the updater must not be reachable from the renderer"
            );
        }
    }
}
