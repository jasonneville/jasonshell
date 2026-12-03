//! Structured reliability guards (`syn`, no regex over source text), following `ipc/inventory_guard_tests.rs`.
//!
//! They pin the structural promises of the reliability audit items that behaviour tests cannot see (what a function
//! body may contain, which module may call what, in which order a final lane acts):
//!
//! * WIN-10: no unbounded "sleep and retry until released" native release loop;
//! * WIN-35: no shell delete (`SHFileOperationW`, `FOF_*`), permanent-delete helpers exist only under `cfg(test)`,
//!   the delete command only stages recoverable items;
//! * the four JSON stores persist through `atomic_file::write_atomic`;
//! * WIN-11/12: the low-level keyboard callbacks stay passive and allocation/lock/log free, the Search hook thread
//!   has no Tauri access and the hotkey thread does not host the hook;
//! * WIN-24: the `ProcessFailed` closure only hands off, only the glue module touches the API, relaunch history has
//!   one call site, the policy is pure `std`, the relaunch spawn lives in the final lane before termination, the
//!   session-end flag has fixed writers, and nothing renderer-callable was added.
//!
//! Skipped on purpose (already proven by behaviour tests): flush-before-replace order of the atomic write
//! (`atomic_file_tests`), browser-exit job order and "never inline in the callback" (`webview_recovery::glue_tests`),
//! freshness / fence ordering of the Search hook (`search_hook_callback_tests`), release retry semantics
//! (`native_release_tests`).
//!
//! Every guard is a pure function over a parsed `syn::File`; each has a self-test proving it fails on a bad snippet
//! and passes on a good one. Known limits: calls are matched by path/method name, macros are not expanded (their
//! token identifiers are scanned), and only the function bodies named here are inspected, not what they call.
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use syn::{punctuated::Punctuated, visit::Visit};

// ---------------------------------------------------------------- source access

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn is_test_file(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.contains("tests") || stem.contains("_test"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "bin") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(&path) {
            out.push(path);
        }
    }
}

/// Every non-test source file of the shell, parsed: `(path relative to src/ with '/', syntax)`. (`syn` trees are not
/// `Send`, so nothing is cached across tests.)
fn sources() -> Vec<(String, syn::File)> {
    let src = manifest_dir().join("src");
    let mut paths = Vec::new();
    rust_files(&src, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read source");
            let file = syn::parse_file(&text)
                .unwrap_or_else(|error| panic!("{} does not parse: {error}", path.display()));
            let rel = path
                .strip_prefix(&src)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            (rel, file)
        })
        .collect()
}

/// One production file, leaked so function bodies can borrow it for the whole test.
fn source(rel: &str) -> &'static syn::File {
    let path = manifest_dir().join("src").join(rel);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    Box::leak(Box::new(
        syn::parse_file(&text).unwrap_or_else(|error| panic!("{rel} does not parse: {error}")),
    ))
}

fn snippet(text: &str) -> syn::File {
    syn::parse_file(text).expect("snippet parses")
}

// ---------------------------------------------------------------- cfg(test) filtering

fn cfg_requires_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::List(list) if list.path.is_ident("all") => list
            .parse_args_with(Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
            .map(|nested| nested.iter().any(cfg_requires_test))
            .unwrap_or(false),
        _ => false,
    }
}

fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .map(|meta| cfg_requires_test(&meta))
                .unwrap_or(false)
    })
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

struct ProdFn<'a> {
    name: String,
    attrs: &'a [syn::Attribute],
    block: &'a syn::Block,
}

/// Functions compiled outside `cfg(test)`: free functions, inline-module functions and impl methods.
fn prod_fns<'a>(items: &'a [syn::Item], out: &mut Vec<ProdFn<'a>>) {
    for item in items {
        match item {
            syn::Item::Fn(function) if !has_cfg_test(&function.attrs) => out.push(ProdFn {
                name: function.sig.ident.to_string(),
                attrs: &function.attrs,
                block: &function.block,
            }),
            syn::Item::Mod(module) if !has_cfg_test(&module.attrs) => {
                if let Some((_, inner)) = &module.content {
                    prod_fns(inner, out);
                }
            }
            syn::Item::Impl(implementation) if !has_cfg_test(&implementation.attrs) => {
                for entry in &implementation.items {
                    if let syn::ImplItem::Fn(function) = entry {
                        if !has_cfg_test(&function.attrs) {
                            out.push(ProdFn {
                                name: function.sig.ident.to_string(),
                                attrs: &function.attrs,
                                block: &function.block,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn fns_of(file: &syn::File) -> Vec<ProdFn<'_>> {
    let mut out = Vec::new();
    prod_fns(&file.items, &mut out);
    out
}

fn find_fn<'a>(file: &'a syn::File, name: &str) -> ProdFn<'a> {
    let mut found: Vec<ProdFn<'a>> = fns_of(file)
        .into_iter()
        .filter(|function| function.name == name)
        .collect();
    assert_eq!(found.len(), 1, "expected exactly one production fn {name}");
    found.remove(0)
}

// ---------------------------------------------------------------- facts about a piece of syntax

fn path_text(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn last_segment(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// Everything the guards look at, collected in source order.
#[derive(Default, Debug)]
struct Facts {
    /// Joined path of every path call (`std::thread::sleep`).
    calls: Vec<String>,
    /// Method names (`lock`, `spawn`).
    methods: Vec<String>,
    /// Joined path of every macro (`tracing::warn`, `format`).
    macros: Vec<String>,
    /// Every identifier, including those inside macro token streams, `use` trees and types.
    idents: BTreeSet<String>,
    /// Calls, methods and macros in source order: `path`, `.method`, `name!`.
    events: Vec<String>,
    /// `(callee last segment, literal)` for calls whose first argument is a bool literal.
    bool_calls: Vec<(String, bool)>,
    /// `LRESULT(1)` style calls with the integer literal `1`.
    lresult_one: bool,
    tries: usize,
    returns: usize,
}

impl Facts {
    fn of_block(block: &syn::Block) -> Facts {
        let mut facts = Facts::default();
        facts.visit_block(block);
        facts
    }

    fn of_expr(expr: &syn::Expr) -> Facts {
        let mut facts = Facts::default();
        facts.visit_expr(expr);
        facts
    }

    /// Facts of every production item of a file (functions, impls, inline modules, uses, statics).
    fn of_file(file: &syn::File) -> Facts {
        fn walk(items: &[syn::Item], facts: &mut Facts) {
            for item in items {
                match item {
                    syn::Item::Fn(function) => {
                        if !has_cfg_test(&function.attrs) {
                            facts.visit_item_fn(function);
                        }
                    }
                    syn::Item::Mod(module) => {
                        if !has_cfg_test(&module.attrs) {
                            if let Some((_, inner)) = &module.content {
                                walk(inner, facts);
                            }
                        }
                    }
                    syn::Item::Impl(implementation) => {
                        if !has_cfg_test(&implementation.attrs) {
                            for entry in &implementation.items {
                                let skip = matches!(entry, syn::ImplItem::Fn(function) if has_cfg_test(&function.attrs));
                                if !skip {
                                    facts.visit_impl_item(entry);
                                }
                            }
                        }
                    }
                    other => facts.visit_item(other),
                }
            }
        }
        let mut facts = Facts::default();
        walk(&file.items, &mut facts);
        facts
    }

    fn called(&self, last: &str) -> bool {
        self.calls.iter().any(|call| last_segment(call) == last)
    }

    fn method(&self, name: &str) -> bool {
        self.methods.iter().any(|method| method == name)
    }

    fn mentions(&self, name: &str) -> bool {
        self.idents.contains(name)
    }

    fn position(&self, event: &str) -> Option<usize> {
        self.events.iter().position(|candidate| candidate == event)
    }
}

fn scan_tokens(tokens: proc_macro2::TokenStream, facts: &mut Facts) {
    for tree in tokens {
        match tree {
            proc_macro2::TokenTree::Ident(ident) => {
                facts.idents.insert(ident.to_string());
            }
            proc_macro2::TokenTree::Group(group) => scan_tokens(group.stream(), facts),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for Facts {
    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        self.idents.insert(ident.to_string());
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(callee) = &*node.func {
            let joined = path_text(&callee.path);
            self.events.push(joined.clone());
            if let Some(syn::Expr::Lit(literal)) = node.args.first() {
                match &literal.lit {
                    syn::Lit::Bool(value) => self
                        .bool_calls
                        .push((last_segment(&joined).to_owned(), value.value)),
                    syn::Lit::Int(value)
                        if last_segment(&joined) == "LRESULT" && value.base10_digits() == "1" =>
                    {
                        self.lresult_one = true;
                    }
                    _ => {}
                }
            }
            self.calls.push(joined);
        }
        syn::visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        self.visit_expr(&node.receiver);
        let name = node.method.to_string();
        self.events.push(format!(".{name}"));
        self.methods.push(name);
        self.visit_ident(&node.method);
        for argument in &node.args {
            self.visit_expr(argument);
        }
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let joined = path_text(&node.path);
        self.events.push(format!("{joined}!"));
        self.macros.push(joined);
        scan_tokens(node.tokens.clone(), self);
        syn::visit::visit_macro(self, node);
    }

    fn visit_expr_try(&mut self, node: &'ast syn::ExprTry) {
        self.tries += 1;
        syn::visit::visit_expr_try(self, node);
    }

    fn visit_expr_return(&mut self, node: &'ast syn::ExprReturn) {
        self.returns += 1;
        syn::visit::visit_expr_return(self, node);
    }
}

fn mentions_any(facts: &Facts, names: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter(|name| facts.mentions(name))
        .map(|name| (*name).to_owned())
        .collect()
}

// ================================================================ WIN-10: unbounded release loops

const RELEASE_CALLS: &[&str] = &[
    "UnhookWindowsHookEx",
    "UnhookWinEvent",
    "UnregisterHotKey",
    "DestroyWindow",
    "UnregisterClassW",
];

struct LoopScan {
    function: String,
    found: Vec<String>,
}

impl LoopScan {
    fn check(&mut self, kind: &str, facts: Facts) {
        let releases = RELEASE_CALLS.iter().any(|name| facts.mentions(name));
        if releases && facts.mentions("sleep") && !facts.mentions("release_bounded") {
            self.found.push(format!("{} ({kind} loop)", self.function));
        }
    }
}

impl<'ast> Visit<'ast> for LoopScan {
    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        let mut facts = Facts::default();
        facts.visit_expr_while(node);
        self.check("while", facts);
        syn::visit::visit_expr_while(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        let mut facts = Facts::default();
        facts.visit_expr_loop(node);
        self.check("loop", facts);
        syn::visit::visit_expr_loop(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        let mut facts = Facts::default();
        facts.visit_expr_for_loop(node);
        self.check("for", facts);
        syn::visit::visit_expr_for_loop(self, node);
    }
}

/// Loops that release a native resource, sleep, and do not go through `release_bounded`.
fn unbounded_release_loops(file: &syn::File) -> Vec<String> {
    let mut found = Vec::new();
    for function in fns_of(file) {
        let mut scan = LoopScan {
            function: function.name.clone(),
            found: Vec::new(),
        };
        scan.visit_block(function.block);
        found.extend(scan.found);
    }
    found
}

#[test]
fn no_unbounded_native_release_loop_remains_in_production() {
    let owned = sources();
    let offenders: Vec<String> = owned
        .iter()
        .flat_map(|(rel, file)| {
            unbounded_release_loops(file)
                .into_iter()
                .map(move |found| format!("{rel}: {found}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "sleep-and-retry-forever release loops: {offenders:?}"
    );
}

#[test]
fn release_loop_guard_flags_the_historical_shapes_and_accepts_bounded_code() {
    let bad = snippet(
        r#"
        fn a() { while unsafe { UnhookWindowsHookEx(hook) }.is_err() { std::thread::sleep(d); } }
        fn b() { while !hooks.is_empty() { hooks.retain(|h| !unsafe { UnhookWinEvent(*h) }.as_bool()); thread::sleep(d); } }
        fn c() { loop { match unsafe { UnregisterHotKey(None, 1) } { Ok(()) => break, Err(_) => thread::sleep(d) } } }
        fn d() { for _ in 0..9 { if DestroyWindow(hwnd).is_ok() { break; } sleep(d); } }
        "#,
    );
    assert_eq!(unbounded_release_loops(&bad).len(), 4);
    let good = snippet(
        r#"
        fn ok() { let _ = release_bounded(|| attempt(), || pause()); }
        fn sleeps_only() { loop { thread::sleep(d); } }
        fn releases_only() { while more() { UnhookWinEvent(h); } }
        #[cfg(test)] fn test_only() { loop { UnhookWinEvent(h); thread::sleep(d); } }
        "#,
    );
    assert!(unbounded_release_loops(&good).is_empty());
}

// ================================================================ WIN-35: no shell delete, test-only delete helpers

const PERMANENT_DELETE_FNS: &[&str] = &[
    "delete_path",
    "permanent_delete_path",
    "delete_stack_item_path_async",
    "recycle_path",
];

fn shell_delete_mentions(file: &syn::File) -> Vec<String> {
    Facts::of_file(file)
        .idents
        .into_iter()
        .filter(|name| {
            matches!(
                name.as_str(),
                "SHFileOperationW" | "SHFileOperation" | "FO_DELETE" | "recycle_path"
            ) || name.starts_with("FOF_")
                || name.starts_with("FOFX_")
        })
        .collect()
}

fn permanent_delete_helpers_in_production(file: &syn::File) -> Vec<String> {
    fns_of(file)
        .into_iter()
        .filter(|function| PERMANENT_DELETE_FNS.contains(&function.name.as_str()))
        .map(|function| function.name)
        .collect()
}

/// The user-facing delete command must stage recoverable items and never delete or recycle.
fn delete_command_violations(file: &syn::File) -> Vec<String> {
    let command = find_fn(file, "delete_stack_items");
    let facts = Facts::of_block(command.block);
    let mut problems = Vec::new();
    if !facts.called("stage_deleted_items") {
        problems.push("delete_stack_items does not call stage_deleted_items".to_owned());
    }
    for name in PERMANENT_DELETE_FNS
        .iter()
        .chain(&["remove_dir_all", "remove_file"])
    {
        if facts.called(name) || facts.mentions(name) {
            problems.push(format!("delete_stack_items reaches {name}"));
        }
    }
    problems
}

#[test]
fn production_never_calls_the_shell_file_operation_delete() {
    let owned = sources();
    let offenders: Vec<String> = owned
        .iter()
        .flat_map(|(rel, file)| {
            shell_delete_mentions(file)
                .into_iter()
                .map(move |name| format!("{rel}: {name}"))
        })
        .collect();
    assert!(offenders.is_empty(), "{offenders:?}");
}

#[test]
fn permanent_delete_helpers_exist_only_under_cfg_test() {
    let owned = sources();
    let offenders: Vec<String> = owned
        .iter()
        .flat_map(|(rel, file)| {
            permanent_delete_helpers_in_production(file)
                .into_iter()
                .map(move |name| format!("{rel}: {name}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "production permanent-delete helpers: {offenders:?}"
    );
    // The behavioural delete tests still have their helper.
    let ops =
        fs::read_to_string(manifest_dir().join("src/stack_popup/file_ops.rs")).expect("file_ops");
    let parsed = snippet(&ops);
    let mut every = Vec::new();
    fn collect_all(items: &[syn::Item], out: &mut Vec<(String, bool)>) {
        for item in items {
            if let syn::Item::Fn(function) = item {
                out.push((
                    function.sig.ident.to_string(),
                    has_cfg_test(&function.attrs),
                ));
            }
        }
    }
    collect_all(&parsed.items, &mut every);
    assert!(
        every.contains(&("delete_path".to_owned(), true)),
        "test helper delete_path must stay #[cfg(test)]"
    );
}

#[test]
fn the_delete_command_only_stages_recoverable_items() {
    let problems = delete_command_violations(source("stack_popup.rs"));
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn delete_guards_fail_on_bad_snippets_and_pass_on_good_ones() {
    let shell = snippet("fn f() { let mut op = SHFILEOPSTRUCTW::default(); SHFileOperationW(&mut op); let _ = FOF_ALLOWUNDO; }");
    assert_eq!(shell_delete_mentions(&shell).len(), 2);
    let in_test = snippet("#[cfg(test)] mod t { fn x() { SHFileOperationW(op); } }");
    assert!(
        shell_delete_mentions(&in_test).is_empty(),
        "cfg(test) code is not production"
    );
    assert!(shell_delete_mentions(&snippet("fn f() { stage_deleted_items(a); }")).is_empty());

    let leaked = snippet("fn delete_path(p: &Path) {} pub(crate) async fn delete_stack_item_path_async() {} fn recycle_path() {}");
    assert_eq!(permanent_delete_helpers_in_production(&leaked).len(), 3);
    let gated = snippet("#[cfg(test)] fn delete_path(p: &Path) {} #[cfg(all(test, windows))] fn permanent_delete_path() {}");
    assert!(permanent_delete_helpers_in_production(&gated).is_empty());

    let permanent = snippet(
        "pub async fn delete_stack_items() { delete_path(p); std::fs::remove_dir_all(p); }",
    );
    assert_eq!(
        delete_command_violations(&permanent).len(),
        3,
        "missing staging, delete_path, remove_dir_all"
    );
    let staged =
        snippet("pub async fn delete_stack_items() { stage_deleted_items(owner, paths); }");
    assert!(delete_command_violations(&staged).is_empty());
}

// ================================================================ the four JSON stores use atomic_file

const ATOMIC_STORES: &[&str] = &[
    "settings.rs",
    "ui_state.rs",
    "stack_popup/pins.rs",
    "stack_popup/popup_window.rs",
];
const DUPLICATE_ATOMIC_HELPERS: &[&str] = &["write_file_atomic", "atomic_rename"];

fn store_violations(rel: &str, file: &syn::File) -> Vec<String> {
    let facts = Facts::of_file(file);
    let mut problems = Vec::new();
    if !facts
        .calls
        .iter()
        .any(|call| call.ends_with("atomic_file::write_atomic") || call == "write_atomic")
    {
        problems.push(format!(
            "{rel} does not persist through atomic_file::write_atomic"
        ));
    }
    // Quarantining a corrupt file with `fs::rename` is fine; writing through the lower-level step function is not.
    if facts.called("write_atomic_with") {
        problems.push(format!(
            "{rel} bypasses write_atomic and drives the steps itself"
        ));
    }
    problems
}

fn duplicate_atomic_helpers(file: &syn::File) -> Vec<String> {
    fns_of(file)
        .into_iter()
        .filter(|function| DUPLICATE_ATOMIC_HELPERS.contains(&function.name.as_str()))
        .map(|function| function.name)
        .collect()
}

#[test]
fn settings_ui_state_pins_and_popup_geometry_persist_through_atomic_file() {
    let problems: Vec<String> = ATOMIC_STORES
        .iter()
        .flat_map(|rel| store_violations(rel, source(rel)))
        .collect();
    assert!(problems.is_empty(), "{problems:?}");
    let owned = sources();
    let duplicated: Vec<String> = owned
        .iter()
        .filter(|(rel, _)| rel != "atomic_file.rs")
        .flat_map(|(rel, file)| {
            duplicate_atomic_helpers(file)
                .into_iter()
                .map(move |name| format!("{rel}: {name}"))
        })
        .collect();
    assert!(
        duplicated.is_empty(),
        "duplicated atomic write helpers: {duplicated:?}"
    );
}

#[test]
fn store_guard_fails_on_a_private_rename_write_and_passes_on_the_shared_one() {
    let bad = snippet(
        "fn save(p: &Path, b: &[u8]) { std::fs::write(&tmp, b); std::fs::rename(&tmp, p); }",
    );
    assert_eq!(store_violations("x.rs", &bad).len(), 1);
    let bypass = snippet("fn save(p: &Path, b: &[u8]) { crate::atomic_file::write_atomic(p, b); atomic_file::write_atomic_with(p, b, &mut ops); }");
    assert_eq!(store_violations("x.rs", &bypass).len(), 1);
    let good = snippet("fn save(p: &Path, b: &[u8]) -> io::Result<()> { crate::atomic_file::write_atomic(p, b) } fn quarantine(p: &Path, q: &Path) { fs::rename(p, q); }");
    assert!(store_violations("x.rs", &good).is_empty());
    assert_eq!(
        duplicate_atomic_helpers(&snippet("fn write_file_atomic() {} fn atomic_rename() {}")).len(),
        2
    );
    assert!(duplicate_atomic_helpers(&snippet("#[cfg(test)] fn atomic_rename() {}")).is_empty());
}

// ================================================================ WIN-11/12: hook callbacks and threads

const CALLBACK_FORBIDDEN_MACROS: &[&str] = &[
    "format", "vec", "println", "eprintln", "print", "eprint", "trace", "debug", "info", "warn",
    "error", "log",
];
const CALLBACK_FORBIDDEN_METHODS: &[&str] = &[
    "lock",
    "try_lock",
    "to_string",
    "to_owned",
    "to_vec",
    "collect",
    "emit",
    "emit_to",
    "send",
];
const CALLBACK_FORBIDDEN_IDENTS: &[&str] = &[
    "GetAsyncKeyState",
    "Mutex",
    "RwLock",
    "String",
    "Vec",
    "Box",
    "tracing",
    "observability",
    "emit_to",
];

/// The LL keyboard callback runs inside the system's input path: no logging, locks, allocation, IPC or async-state
/// queries.
fn ll_callback_violations(facts: &Facts) -> Vec<String> {
    let mut problems = Vec::new();
    for mac in &facts.macros {
        let last = last_segment(mac);
        if CALLBACK_FORBIDDEN_MACROS.contains(&last) || mac.starts_with("tracing") {
            problems.push(format!("macro {mac}!"));
        }
    }
    for method in &facts.methods {
        if CALLBACK_FORBIDDEN_METHODS.contains(&method.as_str()) {
            problems.push(format!("method .{method}()"));
        }
    }
    for name in mentions_any(facts, CALLBACK_FORBIDDEN_IDENTS) {
        problems.push(format!("identifier {name}"));
    }
    problems
}

fn search_hook_thread_violations(facts: &Facts) -> Vec<String> {
    let mut problems: Vec<String> = mentions_any(
        facts,
        &[
            "AppHandle",
            "app_handle",
            "ReplaceRequest",
            "emit",
            "emit_to",
            "Emitter",
        ],
    )
    .into_iter()
    .map(|name| format!("hook thread mentions {name}"))
    .collect();
    if !facts.mentions("release_bounded") {
        problems.push("hook thread does not release through release_bounded".to_owned());
    }
    if !facts.mentions("GetMessageW") {
        problems.push("hook thread loop is not message retrieval".to_owned());
    }
    problems
}

fn hotkey_thread_hosts_hook(facts: &Facts) -> Vec<String> {
    mentions_any(
        facts,
        &["SetWindowsHookExW", "UnhookWindowsHookEx", "WH_KEYBOARD_LL"],
    )
}

fn passive_escape_violations(facts: &Facts) -> Vec<String> {
    let mut problems = Vec::new();
    if facts.lresult_one {
        problems.push("the Escape observer swallows a key (LRESULT(1))".to_owned());
    }
    if !facts.called("CallNextHookEx") {
        problems.push("the Escape observer does not pass the event on".to_owned());
    }
    problems
}

#[test]
fn the_search_keyboard_callback_is_passive_and_free_of_logging_locks_and_allocation() {
    let callback = find_fn(source("windows_key_hook.rs"), "search_keyboard_hook");
    let facts = Facts::of_block(callback.block);
    assert!(
        facts.called("CallNextHookEx"),
        "the callback forwards input"
    );
    let problems = ll_callback_violations(&facts);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_snip_escape_observer_callback_stays_passive_and_light() {
    let callback = find_fn(source("snipping/escape.rs"), "keyboard");
    let facts = Facts::of_block(callback.block);
    let mut problems = passive_escape_violations(&facts);
    problems.extend(
        ll_callback_violations(&facts)
            .into_iter()
            // The observer's own bounded record/route helpers are allowed to name channels and shared owners.
            .filter(|problem| !problem.contains("identifier")),
    );
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_search_hook_thread_has_no_tauri_access_and_the_hotkey_thread_does_not_host_the_hook() {
    let file = source("windows_key_hook.rs");
    let hook = Facts::of_block(find_fn(file, "run_search_hook_thread").block);
    let problems = search_hook_thread_violations(&hook);
    assert!(problems.is_empty(), "{problems:?}");
    let hotkeys = Facts::of_block(find_fn(file, "run_hotkey_thread").block);
    assert_eq!(hotkey_thread_hosts_hook(&hotkeys), Vec::<String>::new());
}

#[test]
fn hook_guards_fail_on_bad_snippets_and_pass_on_good_ones() {
    let bad = Facts::of_block(
        &snippet(
            r#"fn cb() {
                tracing::warn!("key {}", 1);
                let s = format!("x");
                let g = STATE.lock().unwrap();
                let _ = GetAsyncKeyState(0x20);
                let owned = key.to_string();
                emit_to(app, "x");
                let v: Vec<u8> = Vec::new();
            }"#,
        )
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Fn(function) => Some((*function.block).clone()),
            _ => None,
        })
        .expect("fn"),
    );
    let problems = ll_callback_violations(&bad);
    for needle in [
        "tracing::warn",
        "format",
        ".lock()",
        ".to_string()",
        "GetAsyncKeyState",
        "Vec",
    ] {
        assert!(
            problems.iter().any(|problem| problem.contains(needle)),
            "missing {needle}: {problems:?}"
        );
    }
    let good = Facts::of_block(
        &syn::parse_str::<syn::Block>("{ if code < 0 { return CallNextHookEx(None, code, w, l); } SLOT.with(|s| s.borrow_mut().take()); CallNextHookEx(None, code, w, l) }")
            .expect("block"),
    );
    assert!(ll_callback_violations(&good).is_empty());

    let thread = |text: &str| Facts::of_block(&syn::parse_str::<syn::Block>(text).expect("block"));
    assert!(
        search_hook_thread_violations(&thread(
            "{ let a: AppHandle = app; let r = ReplaceRequest::new(); GetMessageW(); }"
        ))
        .len()
            >= 3
    );
    assert!(search_hook_thread_violations(&thread(
        "{ release_bounded(|| 1, || ()); while GetMessageW(m) { } }"
    ))
    .is_empty());
    assert_eq!(
        hotkey_thread_hosts_hook(&thread("{ SetWindowsHookExW(WH_KEYBOARD_LL, cb); }")).len(),
        2
    );
    assert!(hotkey_thread_hosts_hook(&thread("{ RegisterHotKey(None, 1, m, k); }")).is_empty());

    assert_eq!(
        passive_escape_violations(&thread("{ LRESULT(1) }")).len(),
        2
    );
    assert!(
        passive_escape_violations(&thread("{ CallNextHookEx(None, code, msg, data) }")).is_empty()
    );
}

// ================================================================ WIN-24: web view process-failure recovery

const WEBVIEW_GLUE: &str = "webview_recovery/mod.rs";
const CALLBACK_FORBIDDEN_CALLS: &[&str] = &[
    "reload",
    "eval",
    "navigate",
    "cancel_snip",
    "request_exit",
    "begin_graceful_exit",
    "terminate_current_process",
    "spawn",
    "close",
    "destroy",
    "run_on_main_thread",
    "permit_and_record",
    "relaunch_permitted",
    "lock",
    "sleep",
];

/// The closure handed to `ProcessFailedEventHandler::create` inside `register_failure_handler`.
fn process_failed_closure(file: &syn::File) -> Facts {
    struct Finder<'a> {
        found: Vec<&'a syn::Expr>,
    }
    impl<'ast> Visit<'ast> for Finder<'ast> {
        fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
            if let syn::Expr::Path(callee) = &*node.func {
                if path_text(&callee.path).ends_with("ProcessFailedEventHandler::create") {
                    self.found.extend(node.args.iter());
                }
            }
            syn::visit::visit_expr_call(self, node);
        }
    }
    let function = find_fn(file, "register_failure_handler");
    let mut finder = Finder { found: Vec::new() };
    finder.visit_block(function.block);
    assert_eq!(
        finder.found.len(),
        1,
        "exactly one ProcessFailed handler registration"
    );
    Facts::of_expr(finder.found[0])
}

fn process_failed_closure_violations(facts: &Facts) -> Vec<String> {
    let mut problems = Vec::new();
    if !facts.method("on_process_failed") {
        problems.push("the closure does not hand off to on_process_failed".to_owned());
    }
    for call in facts.calls.iter().chain(&facts.methods) {
        if CALLBACK_FORBIDDEN_CALLS.contains(&last_segment(call)) {
            problems.push(format!("closure calls {call}"));
        }
    }
    for name in mentions_any(
        facts,
        &[
            "fs",
            "File",
            "OpenOptions",
            "Command",
            "Mutex",
            "RwLock",
            "thread",
        ],
    ) {
        problems.push(format!("closure mentions {name}"));
    }
    if !facts.macros.is_empty() {
        problems.push(format!("closure uses macros {:?}", facts.macros));
    }
    problems
}

#[test]
fn the_process_failed_closure_only_classifies_and_hands_off() {
    let facts = process_failed_closure(source(WEBVIEW_GLUE));
    let problems = process_failed_closure_violations(&facts);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn only_the_glue_module_touches_process_failed() {
    let owned = sources();
    let touching: Vec<&str> = owned
        .iter()
        .filter(|(_, file)| {
            Facts::of_file(file)
                .idents
                .iter()
                .any(|name| name.contains("ProcessFailed"))
        })
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert_eq!(touching, vec![WEBVIEW_GLUE]);
}

/// Every non-definition call of `name` in production, as `(file, enclosing fn)`.
fn call_sites(files: &[(String, &syn::File)], name: &str) -> Vec<(String, String)> {
    let mut sites = Vec::new();
    for (rel, file) in files {
        for function in fns_of(file) {
            if function.name != name && Facts::of_block(function.block).called(name) {
                sites.push((rel.clone(), function.name.clone()));
            }
        }
    }
    sites
}

#[test]
fn relaunch_history_has_exactly_one_call_site_and_the_policy_is_pure_std() {
    let owned = sources();
    let all: Vec<(String, &syn::File)> = owned
        .iter()
        .map(|(rel, file)| (rel.clone(), file))
        .collect();
    assert_eq!(
        call_sites(&all, "permit_and_record"),
        vec![(WEBVIEW_GLUE.to_owned(), "relaunch_permitted_now".to_owned())]
    );
    for rel in ["webview_recovery/policy.rs", "webview_recovery/history.rs"] {
        let roots = use_roots(source(rel));
        let impure: Vec<&String> = roots
            .iter()
            .filter(|root| !matches!(root.as_str(), "std" | "core" | "self" | "super"))
            .collect();
        assert!(
            impure.is_empty(),
            "{rel} must stay std-only, imports {impure:?}"
        );
    }
    let policy = Facts::of_file(source("webview_recovery/policy.rs"));
    let leaked = mentions_any(
        &policy,
        &[
            "permit_and_record",
            "relaunch_permitted",
            "history",
            "tauri",
            "windows",
            "tracing",
            "Instant",
            "SystemTime",
        ],
    );
    assert!(
        leaked.is_empty(),
        "the policy knows nothing about relaunching, I/O or the clock: {leaked:?}"
    );
}

fn use_roots(file: &syn::File) -> BTreeSet<String> {
    fn roots(tree: &syn::UseTree, out: &mut BTreeSet<String>) {
        match tree {
            syn::UseTree::Path(path) => {
                out.insert(path.ident.to_string());
            }
            syn::UseTree::Name(name) => {
                out.insert(name.ident.to_string());
            }
            syn::UseTree::Rename(rename) => {
                out.insert(rename.ident.to_string());
            }
            syn::UseTree::Group(group) => group.items.iter().for_each(|item| roots(item, out)),
            syn::UseTree::Glob(_) => {}
        }
    }
    let mut out = BTreeSet::new();
    fn walk(
        items: &[syn::Item],
        out: &mut BTreeSet<String>,
        roots: &dyn Fn(&syn::UseTree, &mut BTreeSet<String>),
    ) {
        for item in items {
            match item {
                syn::Item::Use(import) => roots(&import.tree, out),
                syn::Item::Mod(module) => {
                    if let Some((_, inner)) = &module.content {
                        walk(inner, out, roots);
                    }
                }
                _ => {}
            }
        }
    }
    walk(&file.items, &mut out, &|tree, out| roots(tree, out));
    out
}

const EXIT_FNS: &[&str] = &[
    "request_exit_for_installer",
    "request_exit_for_update",
    "request_shell_exit",
];

/// The relaunch spawn lives in the final-lane closure of `request_exit_for_webview_failure`, only when `relaunch`,
/// before `terminate_current_process`, with no arguments and a spawn failure that cannot skip the termination.
fn final_lane_violations(file: &syn::File) -> Vec<String> {
    let function = find_fn(file, "request_exit_for_webview_failure");
    let whole = Facts::of_block(function.block);
    let mut problems = Vec::new();

    struct Lane<'a> {
        closure: Option<&'a syn::ExprClosure>,
        calls: usize,
    }
    impl<'ast> Visit<'ast> for Lane<'ast> {
        fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
            if let syn::Expr::Path(callee) = &*node.func {
                if last_segment(&path_text(&callee.path)) == "begin_graceful_exit" {
                    self.calls += 1;
                    if let Some(syn::Expr::Closure(closure)) = node.args.last() {
                        self.closure = Some(closure);
                    }
                }
            }
            syn::visit::visit_expr_call(self, node);
        }
    }
    let mut lane = Lane {
        closure: None,
        calls: 0,
    };
    lane.visit_block(function.block);
    let (Some(closure), 1) = (lane.closure, lane.calls) else {
        return vec!["request_exit_for_webview_failure must call begin_graceful_exit once with a final-lane closure".to_owned()];
    };
    if closure.capture.is_none() {
        problems.push("the final lane must be a move closure".to_owned());
    }
    let lane_facts = Facts::of_expr(&closure.body);
    for (what, in_whole, in_lane) in [
        (
            "spawn",
            whole.methods.iter().filter(|m| *m == "spawn").count(),
            lane_facts.methods.iter().filter(|m| *m == "spawn").count(),
        ),
        (
            "current_exe",
            whole
                .calls
                .iter()
                .filter(|c| last_segment(c) == "current_exe")
                .count(),
            lane_facts
                .calls
                .iter()
                .filter(|c| last_segment(c) == "current_exe")
                .count(),
        ),
    ] {
        if in_whole != 1 || in_lane != 1 {
            problems.push(format!("{what} must appear exactly once, inside the final lane (whole {in_whole}, lane {in_lane})"));
        }
    }
    let exe = lane_facts
        .events
        .iter()
        .position(|e| last_segment(e) == "current_exe");
    let spawn = lane_facts.position(".spawn");
    let terminate = lane_facts
        .events
        .iter()
        .position(|e| last_segment(e) == "terminate_current_process");
    match (exe, spawn, terminate) {
        (Some(exe), Some(spawn), Some(terminate)) if exe < spawn && spawn < terminate => {}
        other => problems.push(format!(
            "order must be current_exe < spawn < terminate_current_process, got {other:?}"
        )),
    }
    for method in [
        "arg",
        "args",
        "env",
        "envs",
        "current_dir",
        "unwrap",
        "expect",
    ] {
        if lane_facts.method(method) {
            problems.push(format!("the relaunch must not use .{method}()"));
        }
    }
    if lane_facts.tries > 0 || lane_facts.returns > 0 {
        problems.push(
            "a spawn failure must not skip the termination (no ? or return in the lane)".to_owned(),
        );
    }
    for name in ["CREATE_NO_WINDOW", "DETACHED_PROCESS", "Stdio"] {
        if !lane_facts.mentions(name) {
            problems.push(format!("the relaunch must set {name}"));
        }
    }
    // Spawn only under `if relaunch`, terminate outside of it and last.
    struct IfRelaunch(Option<Facts>);
    impl<'ast> Visit<'ast> for IfRelaunch {
        fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
            if matches!(&*node.cond, syn::Expr::Path(path) if path.path.is_ident("relaunch")) {
                let mut facts = Facts::default();
                facts.visit_block(&node.then_branch);
                self.0 = Some(facts);
            }
            syn::visit::visit_expr_if(self, node);
        }
    }
    let mut guarded = IfRelaunch(None);
    guarded.visit_expr(&closure.body);
    match guarded.0 {
        Some(inside) => {
            if !inside.method("spawn") {
                problems.push("the spawn is not under `if relaunch`".to_owned());
            }
            if inside.called("terminate_current_process") {
                problems.push("termination must not depend on `relaunch`".to_owned());
            }
        }
        None => problems.push("no `if relaunch` guard in the final lane".to_owned()),
    }
    problems
}

fn other_exits_violations(file: &syn::File) -> Vec<String> {
    let mut problems = Vec::new();
    for name in EXIT_FNS {
        let facts = Facts::of_block(find_fn(file, name).block);
        for forbidden in mentions_any(
            &facts,
            &[
                "current_exe",
                "relaunch",
                "webview_recovery",
                "history",
                "permit_and_record",
            ],
        ) {
            problems.push(format!("{name} mentions {forbidden}"));
        }
    }
    problems
}

#[test]
fn the_relaunch_spawn_lives_only_in_the_final_lane_before_termination() {
    let problems = final_lane_violations(source("graceful_exit.rs"));
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn normal_installer_and_update_exits_never_relaunch_or_touch_the_history() {
    let problems = other_exits_violations(source("graceful_exit.rs"));
    assert!(problems.is_empty(), "{problems:?}");
}

const SESSION_WRITER_FN: &str = "lifecycle_proc";

/// `(file, enclosing fn, literal)` of every production call of `set_session_ending`, in file order.
fn session_flag_writers(files: &[(String, &syn::File)]) -> Vec<(String, String, bool)> {
    let mut writers = Vec::new();
    for (rel, file) in files {
        for function in fns_of(file) {
            if function.name == "set_session_ending" {
                continue;
            }
            for (name, value) in Facts::of_block(function.block).bool_calls {
                if name == "set_session_ending" {
                    writers.push((rel.clone(), function.name.clone(), value));
                }
            }
        }
    }
    writers
}

#[test]
fn the_session_end_flag_has_fixed_writers_and_one_home() {
    let owned = sources();
    let all: Vec<(String, &syn::File)> = owned
        .iter()
        .map(|(rel, file)| (rel.clone(), file))
        .collect();
    let window = "shell_lifecycle/window.rs".to_owned();
    assert_eq!(
        session_flag_writers(&all),
        vec![
            (window.clone(), SESSION_WRITER_FN.to_owned(), true),
            (window.clone(), SESSION_WRITER_FN.to_owned(), true),
            (window, SESSION_WRITER_FN.to_owned(), false),
        ],
        "EndSession(TRUE), QueryEndSession set; EndSessionCancelled clears; nothing else writes"
    );
    let homes: Vec<&str> = owned
        .iter()
        .filter(|(_, file)| Facts::of_file(file).mentions("SESSION_ENDING"))
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert_eq!(homes, vec!["shell_lifecycle/mod.rs"]);
    // Every non-lifecycle caller only reads.
    let readers = call_sites(&all, "session_ending");
    assert!(
        readers
            .iter()
            .all(|(rel, _)| rel == "webview_recovery/mod.rs"),
        "{readers:?}"
    );
}

/// Names that would reveal a renderer-callable surface for the recovery module.
const SURFACE_METHODS: &[&str] = &["emit", "emit_to", "emit_filter", "listen", "once"];
const SURFACE_IDENTS: &[&str] = &["invoke_handler", "generate_handler"];
const SURFACE_NEEDLES: &[&str] = &[
    "webview-recovery",
    "webview_recovery",
    "process-failed",
    "process_failed",
    "webview-relaunch",
    "webview_relaunch",
];

fn recovery_surface_violations(rel: &str, file: &syn::File) -> Vec<String> {
    let mut problems = Vec::new();
    for function in fns_of(file) {
        if is_tauri_command(function.attrs) {
            problems.push(format!("{rel}: {} is a tauri command", function.name));
        }
    }
    let facts = Facts::of_file(file);
    for method in SURFACE_METHODS {
        if facts.method(method) {
            problems.push(format!("{rel}: calls .{method}()"));
        }
    }
    for name in mentions_any(&facts, SURFACE_IDENTS) {
        problems.push(format!("{rel}: mentions {name}"));
    }
    problems
}

fn json_mentions(value: &Value, needles: &[&str], out: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            let lower = text.to_ascii_lowercase();
            out.extend(
                needles
                    .iter()
                    .filter(|needle| lower.contains(*needle))
                    .map(|n| (*n).to_owned()),
            );
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| json_mentions(item, needles, out)),
        Value::Object(map) => map.iter().for_each(|(key, item)| {
            json_mentions(&Value::String(key.clone()), needles, out);
            json_mentions(item, needles, out);
        }),
        _ => {}
    }
}

#[test]
fn nothing_renderer_callable_was_added_for_recovery() {
    let owned = sources();
    let recovery: Vec<&(String, syn::File)> = owned
        .iter()
        .filter(|(rel, _)| rel.starts_with("webview_recovery/"))
        .collect();
    assert!(recovery.len() >= 3, "mod.rs, policy.rs and history.rs");
    let problems: Vec<String> = recovery
        .iter()
        .flat_map(|(rel, file)| recovery_surface_violations(rel, file))
        .collect();
    assert!(problems.is_empty(), "{problems:?}");

    // Inventory, capabilities and permission files: structured data, not source text.
    let mut hits = Vec::new();
    let inventory: Value = serde_json::from_str(
        &fs::read_to_string(manifest_dir().join("ipc/commands.json")).expect("commands.json"),
    )
    .expect("json");
    json_mentions(&inventory, SURFACE_NEEDLES, &mut hits);
    let capabilities = manifest_dir().join("capabilities/generated");
    for entry in fs::read_dir(&capabilities).expect("capabilities") {
        let path = entry.expect("entry").path();
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("capability")).expect("json");
        json_mentions(&value, SURFACE_NEEDLES, &mut hits);
    }
    for entry in
        fs::read_dir(manifest_dir().join("permissions/autogenerated")).expect("permissions")
    {
        let name = entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase();
        hits.extend(
            SURFACE_NEEDLES
                .iter()
                .filter(|needle| name.contains(*needle))
                .map(|n| (*n).to_owned()),
        );
    }
    assert!(
        hits.is_empty(),
        "recovery leaked into the IPC surface: {hits:?}"
    );
}

#[test]
fn recovery_guards_fail_on_bad_snippets_and_pass_on_good_ones() {
    // ProcessFailed closure.
    let wrap = |closure: &str| {
        process_failed_closure(&snippet(&format!(
            "fn register_failure_handler() {{ core.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new({closure})), &mut t); }}"
        )))
    };
    let bad = wrap("move |_, args| { recoverer.reload(&label); STATE.lock(); std::fs::write(p, b); tracing::warn!(\"x\"); Ok(()) }");
    let problems = process_failed_closure_violations(&bad);
    for needle in ["on_process_failed", "reload", "lock", "fs", "macros"] {
        assert!(
            problems.iter().any(|problem| problem.contains(needle)),
            "missing {needle}: {problems:?}"
        );
    }
    assert!(process_failed_closure_violations(&wrap(
        "move |_, args| { recoverer.on_process_failed(&label, instance, raw); Ok(()) }"
    ))
    .is_empty());

    // Only the glue touches ProcessFailed (the detector the real test uses).
    assert!(
        Facts::of_file(&snippet("fn f() { core.add_ProcessFailed(h, t); }"))
            .idents
            .iter()
            .any(|n| n.contains("ProcessFailed"))
    );
    assert!(!Facts::of_file(&snippet("fn f() { core.reload(); }"))
        .idents
        .iter()
        .any(|n| n.contains("ProcessFailed")));

    // One history call site, in the owner.
    let files = [
        ("a.rs".to_owned(), snippet("fn relaunch_permitted_now() { history::permit_and_record(p, now); } fn permit_and_record() {}")),
        ("b.rs".to_owned(), snippet("fn on_process_failed() { permit_and_record(p, now); }")),
    ];
    let refs: Vec<(String, &syn::File)> = files
        .iter()
        .map(|(rel, file)| (rel.clone(), file))
        .collect();
    assert_eq!(
        call_sites(&refs, "permit_and_record").len(),
        2,
        "definitions are not call sites, test code is excluded"
    );
    assert_eq!(
        call_sites(
            &[(
                "c.rs".to_owned(),
                &snippet("#[cfg(test)] fn t() { permit_and_record(p, 1); }")
            )],
            "permit_and_record"
        )
        .len(),
        0
    );
    assert_eq!(
        use_roots(&snippet(
            "use std::fs; use tauri::AppHandle; use crate::x::{a, b};"
        ))
        .into_iter()
        .collect::<Vec<_>>(),
        vec!["crate", "std", "tauri"]
    );

    // Final lane.
    let good_lane = snippet(
        r#"pub(crate) fn request_exit_for_webview_failure(app: &AppHandle, relaunch: bool) {
            begin_graceful_exit(app, || Ok(()), move || {
                if relaunch {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe)
                            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                            .stdin(Stdio::null()).spawn();
                    }
                }
                terminate_current_process();
            })
        }"#,
    );
    assert!(
        final_lane_violations(&good_lane).is_empty(),
        "{:?}",
        final_lane_violations(&good_lane)
    );
    let spawn_after_terminate = snippet(
        r#"fn request_exit_for_webview_failure(app: &AppHandle, relaunch: bool) {
            begin_graceful_exit(app, || Ok(()), move || {
                terminate_current_process();
                if relaunch { let _ = Command::new(std::env::current_exe().unwrap()).creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS).stdin(Stdio::null()).spawn(); }
            })
        }"#,
    );
    assert!(!final_lane_violations(&spawn_after_terminate).is_empty());
    let spawn_before_admission = snippet(
        r#"fn request_exit_for_webview_failure(app: &AppHandle, relaunch: bool) {
            let _ = Command::new(std::env::current_exe().unwrap()).spawn();
            begin_graceful_exit(app, || Ok(()), move || { if relaunch { let _ = std::env::current_exe(); } terminate_current_process(); })
        }"#,
    );
    assert!(!final_lane_violations(&spawn_before_admission).is_empty());
    let unguarded_with_args = snippet(
        r#"fn request_exit_for_webview_failure(app: &AppHandle, relaunch: bool) {
            begin_graceful_exit(app, || Ok(()), move || {
                let exe = std::env::current_exe()?;
                let _ = Command::new(exe).arg("--x").creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS).stdin(Stdio::null()).spawn();
                terminate_current_process();
            })
        }"#,
    );
    let problems = final_lane_violations(&unguarded_with_args);
    assert!(
        problems.iter().any(|p| p.contains(".arg()"))
            && problems.iter().any(|p| p.contains("relaunch")),
        "{problems:?}"
    );

    // Other exits.
    let polluted = snippet(
        "fn request_exit_for_installer() { relaunch(); } fn request_exit_for_update() {} fn request_shell_exit() { std::env::current_exe(); }",
    );
    assert_eq!(other_exits_violations(&polluted).len(), 2);

    // Session flag writers.
    let writers = [("w.rs".to_owned(), snippet("fn lifecycle_proc() { set_session_ending(true); set_session_ending(false); } fn rogue() { crate::shell_lifecycle::set_session_ending(true); } #[cfg(test)] fn t() { set_session_ending(true); }"))];
    let refs: Vec<(String, &syn::File)> = writers
        .iter()
        .map(|(rel, file)| (rel.clone(), file))
        .collect();
    assert_eq!(
        session_flag_writers(&refs),
        vec![
            ("w.rs".to_owned(), "lifecycle_proc".to_owned(), true),
            ("w.rs".to_owned(), "lifecycle_proc".to_owned(), false),
            ("w.rs".to_owned(), "rogue".to_owned(), true),
        ]
    );

    // No renderer-callable surface.
    let command = snippet(
        "#[tauri::command] pub fn recover() {} fn glue(app: &AppHandle) { app.emit(\"x\", 1); }",
    );
    assert_eq!(
        recovery_surface_violations("webview_recovery/x.rs", &command).len(),
        2
    );
    assert!(recovery_surface_violations(
        "webview_recovery/x.rs",
        &snippet("fn glue() { host.reload(l); }")
    )
    .is_empty());
    let mut hits = Vec::new();
    json_mentions(
        &serde_json::json!({"commands": [{"name": "ok"}, {"path": "webview_recovery::reload"}], "permissions": ["allow-process-failed"]}),
        SURFACE_NEEDLES,
        &mut hits,
    );
    assert_eq!(hits, vec!["webview_recovery", "process-failed"]);
    let mut clean = Vec::new();
    json_mentions(
        &serde_json::json!({"windows": ["top-bar"], "permissions": ["allow-ack-state"]}),
        SURFACE_NEEDLES,
        &mut clean,
    );
    assert!(clean.is_empty());
}

// ================================================================ WIN-07 / WIN-19 / RS-03: UI-thread and pool-thread blocking
//
// Live shell smoke is consent-gated, so these are source contracts (no seam exists to drive the real Win32 calls):
//
// * RS-03: a `spawn_blocking` task that only sleeps is a timer parked on the blocking pool. Use an async timer.
// * WIN-19: the shell bar resize writes the work area once (best effort, like the lifecycle path), never through the
//   20 x 50 ms `set_work_area_with_retry*` loop.
// * WIN-07: `AttachThreadInput` is kept on the activation lane (a pool thread, guarded by `attach_allowed` and the
//   hung-window checks) as an accepted residual; `ipc/inventory_guard_tests.rs` guards that no UI-thread command or
//   closure reaches it.

/// `spawn_blocking(.. || sleep(..))` closures whose whole body is a sleep, per enclosing function.
struct SleepTimerScan {
    function: String,
    found: Vec<String>,
}

fn is_sleep_call(expr: &syn::Expr) -> bool {
    match expr {
        syn::Expr::Call(call) => matches!(
            &*call.func,
            syn::Expr::Path(callee) if last_segment(&path_text(&callee.path)) == "sleep"
        ),
        syn::Expr::Block(block) => is_sleep_only_block(&block.block),
        _ => false,
    }
}

fn is_sleep_only_block(block: &syn::Block) -> bool {
    match block.stmts.as_slice() {
        [syn::Stmt::Expr(expr, _)] => is_sleep_call(expr),
        _ => false,
    }
}

impl SleepTimerScan {
    fn inspect_args<'a>(&mut self, args: impl Iterator<Item = &'a syn::Expr>) {
        for argument in args {
            if let syn::Expr::Closure(closure) = argument {
                if is_sleep_call(&closure.body) {
                    self.found.push(format!(
                        "{} (spawn_blocking sleep-only timer)",
                        self.function
                    ));
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for SleepTimerScan {
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(callee) = &*node.func {
            if last_segment(&path_text(&callee.path)) == "spawn_blocking" {
                self.inspect_args(node.args.iter());
            }
        }
        syn::visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if node.method == "spawn_blocking" {
            self.inspect_args(node.args.iter());
        }
        syn::visit::visit_expr_method_call(self, node);
    }
}

fn blocking_pool_sleep_timers(file: &syn::File) -> Vec<String> {
    let mut found = Vec::new();
    for function in fns_of(file) {
        let mut scan = SleepTimerScan {
            function: function.name.clone(),
            found: Vec::new(),
        };
        scan.visit_block(function.block);
        found.extend(scan.found);
    }
    found
}

#[test]
fn rs03_no_blocking_pool_task_is_just_a_sleep_timer() {
    let owned = sources();
    let offenders: Vec<String> = owned
        .iter()
        .flat_map(|(rel, file)| {
            blocking_pool_sleep_timers(file)
                .into_iter()
                .map(move |found| format!("{rel}: {found}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "spawn_blocking used as a sleep timer (parks a pool thread; use an async timer): {offenders:?}"
    );
}

#[test]
fn rs03_guard_flags_sleep_timers_and_accepts_real_blocking_work() {
    let bad = snippet(
        "fn a() { let _ = tauri::async_runtime::spawn_blocking(|| { std::thread::sleep(D); }); }
         fn b() { let _ = spawn_blocking(move || std::thread::sleep(D)); }",
    );
    assert_eq!(blocking_pool_sleep_timers(&bad).len(), 2);
    let good = snippet(
        "fn a() { let _ = spawn_blocking(|| { std::fs::read(\"x\"); std::thread::sleep(D); }); }
         fn b() { let _ = spawn_blocking(|| { work(); }); }",
    );
    assert!(blocking_pool_sleep_timers(&good).is_empty());
}

/// The resize path must not use the retrying work-area writer.
fn resize_runtime_retry_violations(file: &syn::File) -> Vec<String> {
    let facts = Facts::of_block(find_fn(file, "resize_shell_bar_runtime").block);
    let mut found = mentions_any(
        &facts,
        &[
            "set_work_area_with_retry_or_warn",
            "set_work_area_with_retry",
        ],
    );
    if !facts.mentions("sync_work_area_best_effort") {
        found.push("missing single-write sync_work_area_best_effort".to_owned());
    }
    found
}

#[test]
fn win19_shell_bar_resize_writes_the_work_area_once_without_the_retry_loop() {
    let violations = resize_runtime_retry_violations(source("appbar.rs"));
    assert!(
        violations.is_empty(),
        "resize_shell_bar_runtime must use the single best-effort work-area write: {violations:?}"
    );
}

#[test]
fn win19_guard_flags_the_retry_writer_and_accepts_the_single_write() {
    let bad = snippet(
        "fn resize_shell_bar_runtime() { resize(|rect| set_work_area_with_retry_or_warn(rect, \"x\")); }",
    );
    assert_eq!(resize_runtime_retry_violations(&bad).len(), 2);
    let good = snippet(
        "fn resize_shell_bar_runtime() { resize(|rect| sync_work_area_best_effort(rect, \"x\")); }",
    );
    assert!(resize_runtime_retry_violations(&good).is_empty());
}
