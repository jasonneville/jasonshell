use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

// The command inventory is `ipc/commands.json`: the single structured source for
// the handler list, the typed bindings (tauri-specta), the per-window runtime
// policy table and the per-window capability files under
// `capabilities/generated/`. This script fails closed on any malformed or
// inconsistent entry. `ipc/windows.json` is the companion that names each
// window's *core* (non-command) permissions; command grants come only from
// `windows` in `commands.json`.
const COMMANDS_FILE: &str = "ipc/commands.json";
const WINDOWS_FILE: &str = "ipc/windows.json";
const CAPABILITY_DIR: &str = "capabilities/generated";

const KNOWN_WINDOWS: &[&str] = &[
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
    "secondary-bar-*",
    "settings-panel",
    "snip-overlay-*",
    "snip-preview-*",
    "speech-history-panel",
    "speech-indicator",
    "stack-popup",
    "task-gallery",
    "task-preview",
    "terminal-panel",
    "top-bar",
    "tray-panel",
];

/// Core permissions a renderer may hold. Anything else (notably `core:default`,
/// every `*:default` set, and any emit permission) fails the build.
const ALLOWED_CORE_PERMISSIONS: &[&str] = &[
    "core:event:allow-listen",
    "core:event:allow-unlisten",
    "core:window:allow-is-visible",
    "core:window:allow-show",
    "core:window:allow-hide",
];

const REASON_CATEGORIES: &[&str] = &["window-geometry", "in-memory", "timing-critical"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandEntry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    note: Option<String>,
    /// Only for `main` commands that unavoidably block (documented, audited exemption).
    #[serde(default)]
    blocking_exempt: Option<String>,
    /// Required when `windows` is empty: the registered command is a native or
    /// automation contract and deliberately has no renderer grant.
    #[serde(default)]
    contract: Option<String>,
    /// The command returns a raw `tauri::ipc::Response`, which has no specta type:
    /// it stays in the invoke handler but is left out of the generated bindings.
    #[serde(default)]
    raw_response: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowEntry {
    description: String,
    #[serde(default)]
    core: Vec<String>,
}

fn is_ident(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && !value.as_bytes()[0].is_ascii_digit()
}

fn validate(commands: &[CommandEntry]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let mut previous: Option<&str> = None;
    for command in commands {
        let name = command.name.as_str();
        if !is_ident(name) {
            return Err(format!("invalid command name: {name}"));
        }
        if previous.is_some_and(|previous| previous >= name) {
            return Err(format!("commands.json must be sorted by name at: {name}"));
        }
        previous = Some(name);
        if !names.insert(name) {
            return Err(format!("duplicate command: {name}"));
        }
        let segments: Vec<&str> = command.path.split("::").collect();
        if segments.iter().any(|segment| !is_ident(segment)) {
            return Err(format!("invalid path for {name}: {}", command.path));
        }
        if segments.last().copied() != Some(name) {
            return Err(format!(
                "command name must equal the last path segment: {name} vs {}",
                command.path
            ));
        }
        let mut seen_windows = BTreeSet::new();
        for window in &command.windows {
            if !KNOWN_WINDOWS.contains(&window.as_str()) {
                return Err(format!("unknown window label for {name}: {window}"));
            }
            if !seen_windows.insert(window) {
                return Err(format!("duplicate window label for {name}: {window}"));
            }
        }
        if command.windows.is_empty() {
            let contract = command.contract.as_deref().unwrap_or("").trim();
            if contract.len() < 16 {
                return Err(format!(
                    "{name} has no window grant: document why it stays registered in `contract`"
                ));
            }
        } else if command.contract.is_some() {
            return Err(format!(
                "{name} is granted to windows, so it must not carry a `contract` note"
            ));
        }
        match command.thread.as_str() {
            "async" => {
                if command.reason.is_some() {
                    return Err(format!("async command must not carry a reason: {name}"));
                }
            }
            "main" => {
                let reason = command.reason.as_deref().unwrap_or("").trim();
                let category_ok = REASON_CATEGORIES.iter().any(|category| {
                    reason
                        .strip_prefix(category)
                        .is_some_and(|rest| rest.starts_with(':') && rest[1..].trim().len() > 8)
                });
                if !category_ok {
                    return Err(format!(
                        "main-thread command {name} needs a reason `<category>: <why>` with category in {REASON_CATEGORIES:?}"
                    ));
                }
            }
            other => return Err(format!("unknown thread class for {name}: {other}")),
        }
        if command
            .note
            .as_deref()
            .is_some_and(|note| note.trim().is_empty())
        {
            return Err(format!("empty note for {name}"));
        }
        if let Some(exempt) = command.blocking_exempt.as_deref() {
            if exempt.trim().len() < 24 {
                return Err(format!(
                    "blocking_exempt must explain why the blocking work is acceptable: {name}"
                ));
            }
        }
        // Snipping commands are granted to the dynamic snip windows only, and the
        // snip windows hold nothing else.
        let snipping_path = command.path.starts_with("snipping::");
        let snip_windows = command
            .windows
            .iter()
            .filter(|window| window.starts_with("snip-"))
            .count();
        if snipping_path {
            if snip_windows != command.windows.len() && !command.windows.contains(&"top-bar".into())
            {
                return Err(format!("snipping command {name} has an unexpected window"));
            }
        } else if snip_windows != 0 {
            return Err(format!(
                "only snipping commands may be granted to snip windows: {name}"
            ));
        }
        if command.path.starts_with("quick_command_notification::")
            && command.windows.iter().any(|window| {
                !matches!(
                    window.as_str(),
                    "quick-command-notification" | "command-panel"
                )
            })
        {
            return Err(format!(
                "notification command {name} may only be granted to the banner and the command panel"
            ));
        }
    }
    if commands.len() < 100 {
        return Err("empty or degenerate command inventory".into());
    }
    Ok(())
}

fn validate_windows(windows: &BTreeMap<String, WindowEntry>) -> Result<(), String> {
    for (label, entry) in windows {
        if !KNOWN_WINDOWS.contains(&label.as_str()) {
            return Err(format!("unknown window in {WINDOWS_FILE}: {label}"));
        }
        if entry.description.trim().len() < 8 {
            return Err(format!("window {label} needs a description"));
        }
        let mut seen = BTreeSet::new();
        for permission in &entry.core {
            if !ALLOWED_CORE_PERMISSIONS.contains(&permission.as_str()) {
                return Err(format!(
                    "core permission not allowed for {label}: {permission} (no `core:default`, no `*:default`, no emit)"
                ));
            }
            if !seen.insert(permission) {
                return Err(format!(
                    "duplicate core permission for {label}: {permission}"
                ));
            }
        }
    }
    Ok(())
}

fn load_commands() -> Vec<CommandEntry> {
    let text = fs::read_to_string(COMMANDS_FILE).expect("read ipc/commands.json");
    let commands: Vec<CommandEntry> =
        serde_json::from_str(&text).expect("parse ipc/commands.json (fail closed)");
    if let Err(error) = validate(&commands) {
        panic!("ipc/commands.json is invalid: {error}");
    }
    commands
}

fn load_windows() -> BTreeMap<String, WindowEntry> {
    let text = fs::read_to_string(WINDOWS_FILE).expect("read ipc/windows.json");
    let windows: BTreeMap<String, WindowEntry> =
        serde_json::from_str(&text).expect("parse ipc/windows.json (fail closed)");
    if let Err(error) = validate_windows(&windows) {
        panic!("ipc/windows.json is invalid: {error}");
    }
    windows
}

/// `macro_rules!` expanding to the tauri-specta command collection for every
/// command: the same list drives the invoke handler and the generated bindings.
///
/// `tauri_specta::collect_commands!` needs the `__tauri_command_name_*` macros that
/// only newer `tauri-macros` emit, so the identical expansion (tauri's
/// `generate_handler!` + specta's `collect_functions!`, no renames) is spelled out
/// here against `tauri_specta::internal::command`.
fn handler_macro(commands: &[CommandEntry]) -> String {
    let mut paths = String::new();
    let mut typed_paths = String::new();
    let mut names = String::new();
    for command in commands {
        if command.raw_response.is_none() {
            typed_paths.push_str(&format!("            crate::{},\n", command.path));
        }
        paths.push_str(&format!("            crate::{},\n", command.path));
        names.push_str(&format!(
            "            ({:?}, {:?}),\n",
            command.name, command.name
        ));
    }
    let mut source =
        String::from("// Generated by build.rs from ipc/commands.json. Do not edit.\n");
    source.push_str(
        "macro_rules! ipc_commands {\n    () => {\n        tauri_specta::internal::command(",
    );
    source.push_str(&format!(
        "\n            ::tauri::generate_handler![{paths}],\n            ::specta::function::collect_functions![{typed_paths}],\n            &[{names}],"
    ));
    source.push_str("\n        )\n    };\n}\n");
    source
}

/// `pub const NAME: &str = "name";` for every command plus `ALL`, included by
/// `contracts::commands` so no hand-written command list remains.
fn command_constants(commands: &[CommandEntry]) -> String {
    let mut source = String::from(
        "// Generated by build.rs from ipc/commands.json. Do not edit.
",
    );
    for command in commands {
        source.push_str(&format!(
            "pub const {}: &str = {:?};
",
            command.name.to_ascii_uppercase(),
            command.name
        ));
    }
    source.push_str(
        "pub const ALL: &[&str] = &[
",
    );
    for command in commands {
        source.push_str(&format!(
            "    {},
",
            command.name.to_ascii_uppercase()
        ));
    }
    source.push_str(
        "];
",
    );
    source
}

/// Runtime policy table: command -> window labels (exact, or `prefix*`).
fn policy_source(commands: &[CommandEntry]) -> String {
    let mut source = String::from(
        "// Generated by build.rs from ipc/commands.json. Do not edit.\n\
         /// Window labels (exact, or a trailing `*` prefix glob) allowed to call each command.\n\
         pub static COMMAND_WINDOWS: &[(&str, &[&str])] = &[\n",
    );
    for command in commands {
        let windows: Vec<String> = command
            .windows
            .iter()
            .map(|window| format!("{window:?}"))
            .collect();
        source.push_str(&format!(
            "    ({:?}, &[{}]),\n",
            command.name,
            windows.join(", ")
        ));
    }
    source.push_str("];\n");
    source
}

fn permission_identifier(command: &str) -> String {
    format!("allow-{}", command.replace('_', "-"))
}

fn capability_file_name(label: &str) -> String {
    format!("{}.json", label.trim_end_matches("-*"))
}

fn capability_source(
    label: &str,
    window: Option<&WindowEntry>,
    commands: &[&CommandEntry],
) -> String {
    let mut permissions: Vec<String> = Vec::new();
    if let Some(window) = window {
        permissions.extend(window.core.iter().cloned());
    }
    permissions.extend(
        commands
            .iter()
            .map(|command| permission_identifier(&command.name)),
    );
    let description = window.map_or("Generated command grants.", |window| {
        window.description.as_str()
    });
    let mut source = String::from("{\n");
    source.push_str("  \"$schema\": \"../../gen/schemas/desktop-schema.json\",\n");
    source.push_str(&format!(
        "  \"identifier\": \"ipc-{}\",\n",
        label.trim_end_matches("-*")
    ));
    source.push_str(&format!(
        "  \"description\": {},\n",
        serde_json_string(&format!(
            "Generated by build.rs from ipc/commands.json and ipc/windows.json. Do not edit. {description}"
        ))
    ));
    source.push_str("  \"local\": true,\n");
    source.push_str(&format!("  \"windows\": [{}],\n", serde_json_string(label)));
    source.push_str("  \"permissions\": [\n");
    for (index, permission) in permissions.iter().enumerate() {
        let comma = if index + 1 == permissions.len() {
            ""
        } else {
            ","
        };
        source.push_str(&format!("    {}{comma}\n", serde_json_string(permission)));
    }
    source.push_str("  ]\n}\n");
    source
}

fn serde_json_string(value: &str) -> String {
    serde_json::to_string(value).expect("json string")
}

// EOL-insensitive so a CRLF checkout of the same inventory is not rewritten (BLD-04).
fn unchanged(existing: Option<&str>, generated: &str) -> bool {
    existing
        .is_some_and(|existing| existing.replace("\r\n", "\n") == generated.replace("\r\n", "\n"))
}

fn write_if_changed(path: &Path, content: &str) {
    if !unchanged(fs::read_to_string(path).ok().as_deref(), content) {
        fs::write(path, content)
            .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
    }
}

/// Per-window capability files: one per window that holds any grant. Stale
/// generated files (a window that lost every grant) are removed.
fn write_capabilities(commands: &[CommandEntry], windows: &BTreeMap<String, WindowEntry>) {
    fs::create_dir_all(CAPABILITY_DIR).expect("create capabilities/generated");
    let mut expected = BTreeSet::new();
    for label in KNOWN_WINDOWS {
        let granted: Vec<&CommandEntry> = commands
            .iter()
            .filter(|command| command.windows.iter().any(|window| window == label))
            .collect();
        let window = windows.get(*label);
        let has_core = window.is_some_and(|window| !window.core.is_empty());
        if granted.is_empty() && !has_core {
            continue;
        }
        let file = capability_file_name(label);
        write_if_changed(
            &Path::new(CAPABILITY_DIR).join(&file),
            &capability_source(label, window, &granted),
        );
        expected.insert(file);
    }
    for entry in fs::read_dir(CAPABILITY_DIR).expect("read capabilities/generated") {
        let entry = entry.expect("capability entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if !expected.contains(&name) {
            fs::remove_file(entry.path()).expect("remove stale generated capability");
        }
    }
}

fn main() {
    // Keep this build script native under the repo's Cargo compiler wrapper:
    // Tauri's resource/link directives must reach Cargo before Blaze links bins.
    println!("cargo:rerun-if-changed={COMMANDS_FILE}");
    println!("cargo:rerun-if-changed={WINDOWS_FILE}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={CAPABILITY_DIR}");
    let commands = load_commands();
    let windows = load_windows();

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("ipc_handler.rs"), handler_macro(&commands))
        .expect("write generated ipc handler");
    fs::write(out_dir.join("ipc_policy.rs"), policy_source(&commands))
        .expect("write generated ipc policy");
    fs::write(
        out_dir.join("ipc_command_consts.rs"),
        command_constants(&commands),
    )
    .expect("write generated command constants");
    write_capabilities(&commands, &windows);

    // The legacy all-commands permission is gone: every grant is an individual
    // `allow-<command>` permission in a per-window capability.
    let legacy = Path::new("permissions/legacy-shell.toml");
    if legacy.exists() {
        fs::remove_file(legacy).expect("remove legacy command permission inventory");
    }
    // AppManifest requires a static slice. This one finite allocation belongs to
    // the short-lived build process, never the shell runtime.
    let names: Vec<&'static str> = commands
        .iter()
        .map(|command| &*Box::leak(command.name.clone().into_boxed_str()))
        .collect();
    let command_names: &'static [&'static str] = Box::leak(names.into_boxed_slice());
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(command_names))
            .windows_attributes(
                tauri_build::WindowsAttributes::new()
                    .app_manifest(include_str!("windows/app.manifest")),
            ),
    )
    .expect("tauri build failed");
    // Tauri embeds the application manifest for its main binary, not integration
    // tests/examples. Tauri-linked tests import TaskDialogIndirect, which exists
    // only in Common Controls v6, not the default System32 v5 loader binding.
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-examples=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
    }
}
