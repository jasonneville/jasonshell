//! Structured (`syn`) guard for caller authorization of registered commands.
//!
//! Replaces the per-file source-text assertions ("the guard appears before storage"):
//! every command that the inventory grants to windows must receive the invoking
//! `WebviewWindow` and authorize it within its first statements, before any work.
//! The authorization is `ipc::policy::authorize` (generated from `commands.json`) or a
//! named `authorize*` guard that adds an instance check on top of it.
//!
//! Commands whose first statement hands the window to one of `AUTHORIZING_ENTRY_POINTS`
//! are accepted: those helpers resolve the caller as the concrete registered instance
//! (snip registry, Settings hotkey owner, Settings-only model import) before any work.
//!
//! Commands that deliberately take no window are listed in `NO_WINDOW_ARGUMENT`; the ACL
//! capability is their only caller restriction. The list may only shrink.

use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;

#[derive(Deserialize)]
struct Entry {
    name: String,
    windows: Vec<String>,
}

/// Show/hide/resize commands for shell-owned panels: they take no path, handle or user
/// data and return none. Their effects are window state, refresh requests, and a panel's
/// own teardown (e.g. `hide_settings_panel` retires the hotkey capture lease). The ACL
/// grant is their caller restriction.
const NO_WINDOW_ARGUMENT: &[&str] = &[
    "begin_stack_popup_focus_loss_hold",
    "end_stack_popup_focus_loss_hold",
    "hide_audio_panel",
    "hide_calendar_panel",
    "hide_command_panel",
    "hide_quick_launch_panel",
    "hide_quick_launch_panel_on_focus_loss",
    "hide_search_panel",
    "hide_settings_panel",
    "hide_speech_history_panel",
    "hide_stack_popup",
    "hide_task_gallery",
    "hide_task_gallery_on_focus_loss",
    "hide_task_window_preview",
    "hide_terminal_panel",
    "hide_tray_panel",
    "report_shell_surface_runtime_metrics",
    "request_taskbar_windows_refresh",
    "resize_search_panel",
    "show_audio_panel",
    "show_calendar_panel",
    "show_centered_search_panel",
    "show_search_panel",
    "show_settings_panel",
    "show_speech_history_panel",
    "show_terminal_panel",
    "show_tray_panel",
];

/// Helpers that authorize the invoking window itself (concrete-instance checks).
const AUTHORIZING_ENTRY_POINTS: &[&str] = &[
    "worker",
    "worker_with_resolver",
    "settings_hotkey_worker",
    "require_model_settings",
];

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "bin") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_tauri_command(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        let segments: Vec<String> = attr
            .path()
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        segments == ["tauri", "command"] || segments == ["command"]
    })
}

fn takes_webview_window(signature: &syn::Signature) -> bool {
    signature.inputs.iter().any(|input| match input {
        syn::FnArg::Typed(typed) => match &*typed.ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "WebviewWindow"),
            _ => false,
        },
        syn::FnArg::Receiver(_) => false,
    })
}

#[derive(Default)]
struct Authorizes(bool);

impl<'ast> Visit<'ast> for Authorizes {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            if path.path.segments.last().is_some_and(|segment| {
                let name = segment.ident.to_string();
                name.starts_with("authorize") || AUTHORIZING_ENTRY_POINTS.contains(&name.as_str())
            }) {
                self.0 = true;
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    /// Older inline guards compare the caller label and return `unauthorized`.
    fn visit_expr_if(&mut self, expression: &'ast syn::ExprIf) {
        let mut label = LabelRead(false);
        label.visit_expr(&expression.cond);
        let mut rejects = ReturnsErr(false);
        rejects.visit_block(&expression.then_branch);
        if label.0 && rejects.0 {
            self.0 = true;
        }
        syn::visit::visit_expr_if(self, expression);
    }
}

/// True when a block returns an `Err` (so a label comparison actually rejects).
struct ReturnsErr(bool);

impl<'ast> Visit<'ast> for ReturnsErr {
    fn visit_expr_return(&mut self, returned: &'ast syn::ExprReturn) {
        if let Some(syn::Expr::Call(call)) = returned.expr.as_deref() {
            if matches!(&*call.func, syn::Expr::Path(path) if path.path.is_ident("Err")) {
                self.0 = true;
            }
        }
        syn::visit::visit_expr_return(self, returned);
    }
}

struct LabelRead(bool);

impl<'ast> Visit<'ast> for LabelRead {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == "label" {
            self.0 = true;
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

struct CommandScan {
    commands: Vec<(String, bool, bool)>,
}

impl<'ast> Visit<'ast> for CommandScan {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if is_tauri_command(&function.attrs) {
            let mut authorizes = false;
            for statement in function.block.stmts.iter().take(3) {
                let mut scan = Authorizes::default();
                scan.visit_stmt(statement);
                authorizes |= scan.0;
            }
            self.commands.push((
                function.sig.ident.to_string(),
                takes_webview_window(&function.sig),
                authorizes,
            ));
        }
        syn::visit::visit_item_fn(self, function);
    }
}

fn scanned_commands() -> Vec<(String, bool, bool)> {
    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    let mut all = Vec::new();
    for file in files {
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if stem.contains("tests") || stem.contains("_test") {
            continue;
        }
        let text = fs::read_to_string(&file).expect("read source");
        let parsed = syn::parse_file(&text)
            .unwrap_or_else(|error| panic!("parse {}: {error}", file.display()));
        let mut scan = CommandScan {
            commands: Vec::new(),
        };
        scan.visit_file(&parsed);
        all.extend(scan.commands);
    }
    all
}

fn inventory() -> Vec<Entry> {
    let text = fs::read_to_string(manifest_dir().join("ipc/commands.json")).expect("commands.json");
    serde_json::from_str(&text).expect("commands.json parses")
}

#[test]
fn granted_commands_receive_the_window_and_authorize_before_work() {
    let granted: BTreeSet<String> = inventory()
        .into_iter()
        .filter(|entry| !entry.windows.is_empty())
        .map(|entry| entry.name)
        .collect();
    let exempt: BTreeSet<&str> = NO_WINDOW_ARGUMENT.iter().copied().collect();
    let mut no_window = Vec::new();
    let mut unguarded = Vec::new();
    for (name, has_window, authorizes) in scanned_commands() {
        if !granted.contains(&name) {
            continue;
        }
        if !has_window {
            if !exempt.contains(name.as_str()) {
                no_window.push(name);
            }
        } else if !authorizes {
            unguarded.push(name);
        }
    }
    no_window.sort();
    no_window.dedup();
    unguarded.sort();
    unguarded.dedup();
    assert!(
        no_window.is_empty(),
        "commands granted to windows must take the invoking WebviewWindow (or join NO_WINDOW_ARGUMENT with a reason): {no_window:?}"
    );
    assert!(
        unguarded.is_empty(),
        "commands must authorize the caller within their first statements: {unguarded:?}"
    );
}

#[test]
fn exemption_list_only_names_registered_granted_commands_without_a_window() {
    let granted: BTreeSet<String> = inventory()
        .into_iter()
        .filter(|entry| !entry.windows.is_empty())
        .map(|entry| entry.name)
        .collect();
    let scanned = scanned_commands();
    for name in NO_WINDOW_ARGUMENT {
        assert!(granted.contains(*name), "{name} is not a granted command");
        assert!(
            scanned
                .iter()
                .filter(|(command, _, _)| command == name)
                .all(|(_, has_window, _)| !has_window),
            "{name} takes a window now: drop it from NO_WINDOW_ARGUMENT"
        );
    }
}
