//! Structured guards and a mock-runtime proof for native event routing.
//!
//! * `no_broadcast_emit_outside_the_helper` parses every source file with `syn` and
//!   fails on `.emit(` / `.emit_filter(` / `.emit_str*(` calls: events go to a label
//!   through `ipc::emit` only. (`self.emit(..)` / `self.edges.emit(..)` are local
//!   methods of other types, not Tauri emitters.)
//! * `stack_popup_never_targets_the_webview_window_kind` pins the confirmed production
//!   bug class: an `EventTarget::WebviewWindow` emit does not reach listeners of kind
//!   `Window`, so the stack popup uses label (`AnyLabel`) delivery only.
//! * the mock-runtime test proves what `emit_to(label)` reaches.

use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;

fn src_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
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

fn parse(path: &Path) -> syn::File {
    let text = fs::read_to_string(path).expect("read source");
    syn::parse_file(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

#[derive(Default)]
struct EmitScan {
    hits: Vec<String>,
    webview_window_targets: usize,
}

fn receiver_is_local(receiver: &syn::Expr) -> bool {
    match receiver {
        syn::Expr::Path(path) => path.path.is_ident("self"),
        syn::Expr::Field(field) => {
            matches!(&*field.base, syn::Expr::Path(path) if path.path.is_ident("self"))
        }
        _ => false,
    }
}

impl<'ast> Visit<'ast> for EmitScan {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        let forbidden = matches!(
            name.as_str(),
            "emit_filter" | "emit_str" | "emit_str_to" | "emit_str_filter"
        ) || (name == "emit" && !receiver_is_local(&call.receiver));
        if forbidden {
            self.hits.push(name);
        }
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        if segments.ends_with(&["EventTarget".to_string(), "WebviewWindow".to_string()])
            || segments.ends_with(&["EventTarget".to_string(), "webview_window".to_string()])
        {
            self.webview_window_targets += 1;
        }
        // An `Any` target turns a targeted emit back into a broadcast.
        if segments.ends_with(&["EventTarget".to_string(), "Any".to_string()])
            || segments.ends_with(&["EventTarget".to_string(), "any".to_string()])
        {
            self.hits.push("EventTarget::Any".to_string());
        }
        syn::visit::visit_path(self, path);
    }
}

fn scan(path: &Path) -> EmitScan {
    let mut scan = EmitScan::default();
    scan.visit_file(&parse(path));
    scan
}

fn production_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    rust_files(&src_dir(), &mut files);
    files.retain(|path| {
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        !(stem.contains("tests") || stem.contains("_test"))
    });
    files
}

#[test]
fn no_broadcast_emit_outside_the_helper() {
    let helper = src_dir().join("ipc").join("emit.rs");
    let mut offenders = Vec::new();
    for path in production_files() {
        if path == helper {
            continue;
        }
        let result = scan(&path);
        if !result.hits.is_empty() {
            offenders.push(format!("{}: {:?}", path.display(), result.hits));
        }
    }
    assert!(
        offenders.is_empty(),
        "events must go through crate::ipc::emit::to_label(s): {offenders:#?}"
    );
}

#[test]
fn stack_popup_never_targets_the_webview_window_kind() {
    let mut offenders = Vec::new();
    for path in production_files() {
        if !path.starts_with(src_dir().join("stack_popup"))
            && path != src_dir().join("stack_popup.rs")
        {
            continue;
        }
        if scan(&path).webview_window_targets > 0 {
            offenders.push(path.display().to_string());
        }
    }
    assert!(
        offenders.is_empty(),
        "EventTarget::WebviewWindow does not reach Window-kind listeners; use ipc::emit::to_label: {offenders:?}"
    );
}

#[test]
fn emit_to_label_reaches_the_labelled_webview_window_and_no_other_window() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri::{Emitter, EventTarget, Listener, WebviewWindowBuilder};

    const EVENT: &str = crate::contracts::events::STACK_FOLDER_CHANGED;
    let app = mock_builder()
        .build(mock_context(noop_assets()))
        .expect("mock app");
    let popup = WebviewWindowBuilder::new(&app, "stack-popup", Default::default())
        .build()
        .expect("popup window");
    let top_bar = WebviewWindowBuilder::new(&app, "top-bar", Default::default())
        .build()
        .expect("top bar window");

    let counter = |hits: &Arc<AtomicUsize>| {
        let hits = Arc::clone(hits);
        move |_event: tauri::Event| {
            hits.fetch_add(1, Ordering::SeqCst);
        }
    };
    // `WebviewWindow::listen` registers a listener of kind `WebviewWindow` (what
    // `getCurrentWebviewWindow().listen` registers from JS); `Window::listen` registers
    // kind `Window` (`getCurrentWindow().listen`).
    let popup_webview = Arc::new(AtomicUsize::new(0));
    let popup_window_kind = Arc::new(AtomicUsize::new(0));
    let top_bar_webview = Arc::new(AtomicUsize::new(0));
    popup.listen(EVENT, counter(&popup_webview));
    popup
        .as_ref()
        .window()
        .listen(EVENT, counter(&popup_window_kind));
    top_bar.listen(EVENT, counter(&top_bar_webview));

    super::emit::to_label(
        &app,
        "stack-popup",
        EVENT,
        serde_json::json!({"watchId": "w1"}),
    )
    .expect("emit");
    assert_eq!(
        popup_webview.load(Ordering::SeqCst),
        1,
        "WebviewWindow-kind listener of the label"
    );
    assert_eq!(
        popup_window_kind.load(Ordering::SeqCst),
        1,
        "Window-kind listener of the label"
    );
    assert_eq!(
        top_bar_webview.load(Ordering::SeqCst),
        0,
        "other labels never receive it"
    );

    // The confirmed production bug: an `EventTarget::WebviewWindow` emit skips the
    // Window-kind listener, which is why stack-popup:folder-changed never arrived.
    app.emit_to(
        EventTarget::WebviewWindow {
            label: "stack-popup".into(),
        },
        EVENT,
        (),
    )
    .expect("targeted emit");
    assert_eq!(popup_webview.load(Ordering::SeqCst), 2);
    assert_eq!(
        popup_window_kind.load(Ordering::SeqCst),
        1,
        "WebviewWindow targets do not match Window-kind listeners"
    );
    assert_eq!(top_bar_webview.load(Ordering::SeqCst), 0);

    // `to_labels` is one targeted delivery per label, never a broadcast.
    super::emit::to_labels(&app, &["top-bar"], EVENT, ()).expect("emit labels");
    assert_eq!(top_bar_webview.load(Ordering::SeqCst), 1);
    assert_eq!(popup_webview.load(Ordering::SeqCst), 2);
}
