//! C8 + H4 contract: the `task-preview` window may call `activate_task_window` (clicking the preview
//! restores/activates like a tile click, no longer maximizes), and the preview commands take an
//! OPTIONAL `request_id` (H4). Generated ACL manifests come from `build.rs`.
use std::{collections::BTreeMap, fs, path::PathBuf};
use tauri::{
    ipc::{Origin, RuntimeAuthority},
    utils::{
        acl::{capability::Capability, manifest::Manifest, resolved::Resolved},
        platform::Target,
    },
};

#[derive(serde::Deserialize)]
struct Entry {
    name: String,
    windows: Vec<String>,
}

fn read(relative: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(root.join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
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

#[test]
fn commands_json_grants_activate_task_window_to_the_task_preview_window() {
    let entries: Vec<Entry> = serde_json::from_str(&read("ipc/commands.json")).unwrap();
    let activate = entries
        .iter()
        .find(|e| e.name == "activate_task_window")
        .expect("activate_task_window listed");
    assert!(
        activate.windows.iter().any(|w| w == "task-preview"),
        "windows: {:?}",
        activate.windows
    );
    // Existing grants are kept.
    for kept in ["bottom-bar", "secondary-bar-*", "top-bar"] {
        assert!(activate.windows.iter().any(|w| w == kept), "{kept} dropped");
    }
}

#[test]
fn resolved_capability_lets_task_preview_activate_but_not_run_window_actions() {
    let authority = authority();
    assert!(allowed(&authority, "activate_task_window", "task-preview"));
    assert!(
        !allowed(&authority, "run_task_window_action", "task-preview"),
        "the preview must not gain destructive window actions"
    );
    // Pre-existing grant: the preview's X button closes the window.
    assert!(allowed(&authority, "close_task_window", "task-preview"));
}

#[test]
fn task_preview_keeps_its_existing_commands() {
    let authority = authority();
    for command in ["show_task_window_preview", "hide_task_window_preview"] {
        assert!(
            allowed(&authority, command, "bottom-bar"),
            "{command} for bottom-bar"
        );
    }
}

#[test]
fn preview_commands_take_an_optional_request_id_and_show_returns_the_id() {
    let source = read("src/task_preview.rs");
    let request = source
        .split("pub struct ShowTaskPreviewRequest")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("ShowTaskPreviewRequest");
    assert!(
        request.contains("request_id: Option<u64>"),
        "ShowTaskPreviewRequest.request_id must be Option<u64>: {request}"
    );
    let hide = source
        .split("pub fn hide_task_window_preview(")
        .nth(1)
        .and_then(|rest| rest.split(") ->").next())
        .expect("hide signature");
    assert!(
        hide.contains("request_id: Option<"),
        "hide request_id must be optional: {hide}"
    );
    let show_sig = source
        .split("pub async fn show_task_window_preview(")
        .nth(1)
        .and_then(|rest| rest.split('{').next())
        .expect("show signature");
    assert!(
        show_sig.contains("Result<crate::ipc::wire::SafeU64, IpcError>")
            || show_sig.contains("Result<u64, IpcError>"),
        "show must return the id it used: {show_sig}"
    );
}

#[test]
fn legacy_allocate_command_still_exists() {
    let source = read("src/task_preview.rs");
    assert!(source.contains("pub fn allocate_task_preview_request_id("));
}
