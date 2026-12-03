//! Structured guards for the IPC command inventory (`ipc/commands.json`).
//!
//! These parse the real sources with `syn` (no regex over source text):
//!
//! * every `#[tauri::command]` function is registered in `commands.json` and every
//!   inventory entry resolves to exactly one such function in the declared module;
//! * a synchronous command must be classified `main` with a categorized reason, an
//!   `async` command must not be, and every async command body awaits something;
//! * synchronous (main-thread) command bodies, plus every function they reach,
//!   never reach blocking primitives (file I/O, child processes, sleeps,
//!   `ShellExecute`, cross-process messages, COM activation, thread joins) and
//!   never take a lock that workers hold across window calls (`native_lane`,
//!   the settings write lock);
//! * async command bodies do not run blocking primitives outside an offload
//!   closure (`run_blocking`, `spawn_blocking`, the main-thread hop, ...).
//!
//! # Resolution model and its limits
//!
//! Functions are indexed by `(module path, name)`; the module path includes inline
//! `mod` blocks (for example the `cfg`'d `imp` modules) and `impl` blocks
//! (`module::Type`). A call is resolved through the caller's `use` aliases, the
//! caller's own module, `crate::`/`self::`/`super::` prefixes, and finally by
//! module-path suffix (`launchers::f` matches module `launchers` or `x::launchers`).
//! When several definitions match (for example `cfg` twins) all of them are
//! scanned. Known limits, deliberately conservative where they matter:
//!
//! * trait-method and method-call dispatch (`value.method()`) is not followed;
//!   only path calls are. Helpers reached through trait objects or closures
//!   stored in variables are invisible to the scan;
//! * macros are not expanded (their token bodies are not scanned);
//! * glob imports (`use foo::*`) are not resolved; a bare call that matches no
//!   alias or same-module function falls back to the same file only;
//! * blocking is recognised by a fixed primitive list, so a new blocking API
//!   must be added to `BLOCKING_LAST_SEGMENTS` / `BLOCKING_PATHS` to be seen.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;

#[derive(Debug, Deserialize)]
struct Entry {
    name: String,
    path: String,
    thread: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    blocking_exempt: Option<String>,
}

#[derive(Clone)]
struct FnDef {
    module: String,
    file: PathBuf,
    body: syn::Block,
    scan: BodyScan,
}

struct CommandFn {
    name: String,
    module: String,
    is_async: bool,
    file: PathBuf,
    scan: BodyScan,
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn inventory() -> Vec<Entry> {
    let text = fs::read_to_string(manifest_dir().join("ipc/commands.json")).expect("commands.json");
    serde_json::from_str(&text).expect("commands.json parses")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            // `bin` targets compile their own subsets and never register commands.
            if path.file_name().is_some_and(|name| name == "bin") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_file(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.contains("tests") || stem.contains("_test"))
}

/// Module path of a source file relative to `src/` (`stack_popup/pins.rs` ->
/// `stack_popup::pins`, `stack_popup.rs` -> `stack_popup`, `main.rs` -> ``).
fn module_of(file: &Path) -> String {
    let relative = file
        .strip_prefix(manifest_dir().join("src"))
        .expect("under src");
    let mut parts: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.pop().expect("file name");
    let stem = last.trim_end_matches(".rs");
    if stem != "mod" && stem != "main" {
        parts.push(stem.to_owned());
    }
    parts.join("::")
}

fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .map(|meta| matches!(meta, syn::Meta::Path(path) if path.is_ident("test")))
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

/// Everything a body does that the guards care about.
#[derive(Default, Clone)]
struct BodyScan {
    awaits: bool,
    /// Blocking primitives reached directly, outside an offload closure.
    blocking: BTreeSet<String>,
    /// Long-held locks taken directly (workers hold them across window calls).
    long_locks: BTreeSet<String>,
    /// Path calls (full segments) made directly, outside an offload closure.
    calls: BTreeSet<Vec<String>>,
    /// Closures handed to the UI thread (`run_on_main`, `hop_to_main`, ...): each
    /// one is a main-thread root of its own, whichever thread builds it.
    main_roots: Vec<BodyScan>,
}

/// Calls whose closure arguments run on the UI thread.
const MAIN_HOP_CALLS: &[&str] = &[
    "run_on_main",
    "run_on_main_timeout",
    "hop_to_main",
    "run_on_main_thread",
];

const BLOCKING_LAST_SEGMENTS: &[&str] = &[
    "ShellExecuteW",
    "ShellExecuteExW",
    "SendMessageTimeoutW",
    "SendMessageTimeoutA",
    "SendMessageW",
    "CoCreateInstance",
    "CoInitializeEx",
    // WIN-07: no timeout form; a hung peer thread wedges the caller (and the UI thread's input queue).
    "AttachThreadInput",
    "WaitForSingleObject",
    "WaitForSingleObjectEx",
    "WaitForMultipleObjects",
    "MsgWaitForMultipleObjects",
];

/// Substrings of a joined path that mean blocking work.
const BLOCKING_PATHS: &[&str] = &["fs::", "Command::new", "thread::sleep"];

/// Methods that block on the filesystem or on another thread.
const BLOCKING_METHODS: &[&str] = &[
    "recv",
    "recv_timeout",
    "is_dir",
    "is_file",
    "exists",
    "canonicalize",
    "metadata",
];

/// Locks that workers hold across window getters or main-thread hops. Taking one
/// on the UI thread deadlocks against such a worker.
const LONG_HELD_LOCKS: &[&str] = &["native_lane", "SETTINGS_WRITE_LOCK"];

/// Calls whose closure arguments run on another thread (or, for the main-thread
/// hop, are handed to the UI thread): what is inside them is not "this body".
const OFFLOAD_CALLS: &[&str] = &[
    "run_blocking",
    "run_blocking_value",
    "spawn_blocking",
    "spawn",
    "hop_to_main",
    "run_on_main",
    "run_on_main_timeout",
    "run_on_main_thread",
    "run_interactive",
    "run_interactive_blocking",
    "run_with_timeout",
    "run",
];

/// A `move` closure handed straight to a call is treated as running elsewhere
/// (thread bodies, worker jobs, lane work). A non-`move` closure (iterator
/// adaptors, callbacks) is assumed to run inline and is scanned as part of the
/// body. Documented limit: a `move` closure that is in fact called inline is
/// missed.
fn is_handed_off(argument: &syn::Expr) -> bool {
    matches!(argument, syn::Expr::Closure(closure) if closure.capture.is_some())
}

fn path_segments(path: &syn::Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect()
}

fn expr_mentions_long_lock(expr: &syn::Expr) -> Option<&'static str> {
    struct Finder(Option<&'static str>);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
            if let Some(last) = node.path.segments.last() {
                let name = last.ident.to_string();
                if let Some(found) = LONG_HELD_LOCKS.iter().find(|lock| **lock == name) {
                    self.0 = Some(found);
                }
            }
            syn::visit::visit_expr_path(self, node);
        }
    }
    let mut finder = Finder(None);
    finder.visit_expr(expr);
    finder.0
}

impl<'ast> Visit<'ast> for BodyScan {
    fn visit_expr_await(&mut self, node: &'ast syn::ExprAwait) {
        self.awaits = true;
        syn::visit::visit_expr_await(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(callee) = &*node.func {
            let segments = path_segments(&callee.path);
            if let Some(last) = segments.last() {
                if BLOCKING_LAST_SEGMENTS.contains(&last.as_str()) {
                    self.blocking.insert(last.clone());
                }
                let joined = segments.join("::");
                for pattern in BLOCKING_PATHS {
                    if joined.contains(pattern) {
                        self.blocking.insert(joined.clone());
                    }
                }
                if OFFLOAD_CALLS.contains(&last.as_str()) {
                    // Visit the arguments that are not closures; closure bodies
                    // run elsewhere. Futures (`async` blocks) stay on this thread.
                    for argument in &node.args {
                        if let syn::Expr::Closure(closure) = argument {
                            if MAIN_HOP_CALLS.contains(&last.as_str()) {
                                let mut root = BodyScan::default();
                                root.visit_expr(&closure.body);
                                self.main_roots.push(root);
                            }
                        } else {
                            self.visit_expr(argument);
                        }
                    }
                    return;
                }
            }
            self.calls.insert(segments);
            self.visit_expr(&node.func);
            for argument in &node.args {
                if !is_handed_off(argument) {
                    self.visit_expr(argument);
                }
            }
            return;
        }
        syn::visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let method = node.method.to_string();
        // `JoinHandle::join()` blocks; `Path::join(x)` takes an argument.
        if method == "join" && node.args.is_empty() {
            self.blocking.insert(".join()".to_owned());
        }
        if BLOCKING_METHODS.contains(&method.as_str()) {
            self.blocking.insert(format!(".{method}()"));
        }
        if method == "lock" || method == "try_lock" || method == "read" || method == "write" {
            if let Some(lock) = expr_mentions_long_lock(&node.receiver) {
                self.long_locks.insert(lock.to_owned());
            }
        }
        if OFFLOAD_CALLS.contains(&method.as_str()) {
            self.visit_expr(&node.receiver);
            for argument in &node.args {
                if let syn::Expr::Closure(closure) = argument {
                    if MAIN_HOP_CALLS.contains(&method.as_str()) {
                        let mut root = BodyScan::default();
                        root.visit_expr(&closure.body);
                        self.main_roots.push(root);
                    }
                } else {
                    self.visit_expr(argument);
                }
            }
            return;
        }
        self.visit_expr(&node.receiver);
        for argument in &node.args {
            if !is_handed_off(argument) {
                self.visit_expr(argument);
            }
        }
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        // A closure that is not an argument of an offload call is assumed to run
        // on this thread (iterator adaptors, callbacks).
        syn::visit::visit_expr_closure(self, node);
    }

    fn visit_expr_macro(&mut self, _node: &'ast syn::ExprMacro) {
        // Macro token bodies are not expanded (documented limit).
    }
}

#[derive(Default)]
struct Index {
    commands: Vec<CommandFn>,
    /// `(module, fn name)` -> every definition (cfg twins included).
    functions: BTreeMap<(String, String), Vec<FnDef>>,
    /// Module -> `use` aliases (`name` -> full path segments).
    aliases: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// Module -> defining file, for the same-file fallback.
    module_files: BTreeMap<String, PathBuf>,
}

fn collect_use_tree(
    tree: &syn::UseTree,
    prefix: &mut Vec<String>,
    out: &mut BTreeMap<String, Vec<String>>,
) {
    match tree {
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_tree(&path.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(name) => {
            let mut full = prefix.clone();
            full.push(name.ident.to_string());
            out.insert(name.ident.to_string(), full);
        }
        syn::UseTree::Rename(rename) => {
            let mut full = prefix.clone();
            full.push(rename.ident.to_string());
            out.insert(rename.rename.to_string(), full);
        }
        syn::UseTree::Group(group) => {
            for item in &group.items {
                collect_use_tree(item, prefix, out);
            }
        }
        syn::UseTree::Glob(_) => {}
    }
}

fn join_module(module: &str, child: &str) -> String {
    if module.is_empty() {
        child.to_owned()
    } else {
        format!("{module}::{child}")
    }
}

fn index_fn(index: &mut Index, module: &str, file: &Path, function: &syn::ItemFn) {
    index_signature(
        index,
        module,
        file,
        &function.attrs,
        &function.sig,
        &function.block,
    );
}

fn index_signature(
    index: &mut Index,
    module: &str,
    file: &Path,
    attrs: &[syn::Attribute],
    sig: &syn::Signature,
    block: &syn::Block,
) {
    if has_cfg_test(attrs) {
        return;
    }
    let name = sig.ident.to_string();
    let mut scan = BodyScan::default();
    scan.visit_block(block);
    if is_tauri_command(attrs) {
        index.commands.push(CommandFn {
            name: name.clone(),
            module: module.to_owned(),
            is_async: sig.asyncness.is_some(),
            file: file.to_path_buf(),
            scan: scan.clone(),
        });
    }
    index
        .functions
        .entry((module.to_owned(), name))
        .or_default()
        .push(FnDef {
            module: module.to_owned(),
            file: file.to_path_buf(),
            body: block.clone(),
            scan,
        });
}

fn scan_items(index: &mut Index, module: &str, file: &Path, items: &[syn::Item]) {
    index
        .module_files
        .entry(module.to_owned())
        .or_insert_with(|| file.to_path_buf());
    for item in items {
        match item {
            syn::Item::Fn(function) => index_fn(index, module, file, function),
            syn::Item::Impl(implementation) => {
                if has_cfg_test(&implementation.attrs) {
                    continue;
                }
                let type_name = match &*implementation.self_ty {
                    syn::Type::Path(path) => path
                        .path
                        .segments
                        .last()
                        .map(|segment| segment.ident.to_string()),
                    _ => None,
                };
                let Some(type_name) = type_name else { continue };
                let type_module = join_module(module, &type_name);
                for member in &implementation.items {
                    if let syn::ImplItem::Fn(method) = member {
                        index_signature(
                            index,
                            &type_module,
                            file,
                            &method.attrs,
                            &method.sig,
                            &method.block,
                        );
                    }
                }
            }
            syn::Item::Use(item_use) => {
                if has_cfg_test(&item_use.attrs) {
                    continue;
                }
                let aliases = index.aliases.entry(module.to_owned()).or_default();
                collect_use_tree(&item_use.tree, &mut Vec::new(), aliases);
            }
            syn::Item::Mod(inner) => {
                if has_cfg_test(&inner.attrs) {
                    continue;
                }
                if let Some((_, items)) = &inner.content {
                    let nested = join_module(module, &inner.ident.to_string());
                    scan_items(index, &nested, file, items);
                }
            }
            _ => {}
        }
    }
}

fn scan_source_text(index: &mut Index, text: &str, module: &str, file: &Path) {
    let syntax = syn::parse_file(text)
        .unwrap_or_else(|error| panic!("{} does not parse: {error}", file.display()));
    scan_items(index, module, file, &syntax.items);
}

fn build_index() -> Index {
    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    files.sort();
    let mut index = Index::default();
    for file in files {
        if is_test_file(&file) {
            continue;
        }
        let text = fs::read_to_string(&file).expect("read source");
        let module = module_of(&file);
        scan_source_text(&mut index, &text, &module, &file);
    }
    index
}

fn parent_module(module: &str) -> String {
    module
        .rsplit_once("::")
        .map(|(parent, _)| parent.to_owned())
        .unwrap_or_default()
}

fn module_matches(candidate: &str, wanted: &str) -> bool {
    candidate == wanted || candidate.ends_with(&format!("::{wanted}"))
}

impl Index {
    /// Definitions a call from `module` through `segments` may reach.
    fn resolve(&self, module: &str, file: &Path, segments: &[String]) -> Vec<&FnDef> {
        let mut found: Vec<&FnDef> = Vec::new();
        let Some(name) = segments.last() else {
            return found;
        };
        if segments.len() == 1 {
            // `use` alias first (cross-module calls), then the caller's module and
            // its ancestors, then the same file.
            if let Some(full) = self
                .aliases
                .get(module)
                .and_then(|aliases| aliases.get(name))
                .filter(|full| full.len() > 1)
            {
                return self.resolve(module, file, full);
            }
            let mut scope = module.to_owned();
            loop {
                if let Some(defs) = self.functions.get(&(scope.clone(), name.clone())) {
                    found.extend(defs.iter());
                }
                if scope.is_empty() {
                    break;
                }
                scope = parent_module(&scope);
            }
            if found.is_empty() {
                for ((candidate_module, candidate), defs) in &self.functions {
                    if candidate == name
                        && self
                            .module_files
                            .get(candidate_module)
                            .is_some_and(|candidate_file| candidate_file == file)
                    {
                        found.extend(defs.iter());
                    }
                }
            }
            return found;
        }
        let mut prefix: Vec<&str> = segments[..segments.len() - 1]
            .iter()
            .map(String::as_str)
            .collect();
        let mut base = None;
        match prefix.first().copied() {
            Some("crate") => {
                prefix.remove(0);
                base = Some(String::new());
            }
            Some("self") => {
                prefix.remove(0);
                base = Some(module.to_owned());
            }
            Some("super") => {
                let mut current = module.to_owned();
                while prefix.first() == Some(&"super") {
                    prefix.remove(0);
                    current = parent_module(&current);
                }
                base = Some(current);
            }
            _ => {}
        }
        // Expand a leading alias (`use crate::launchers; launchers::f()`).
        let expanded: Vec<String>;
        if base.is_none() {
            if let Some(first) = prefix.first() {
                if let Some(full) = self
                    .aliases
                    .get(module)
                    .and_then(|aliases| aliases.get(*first))
                {
                    let mut combined = full.clone();
                    combined.extend(prefix[1..].iter().map(|part| part.to_string()));
                    expanded = combined;
                    prefix = expanded.iter().map(String::as_str).collect();
                    if prefix.first() == Some(&"crate") {
                        prefix.remove(0);
                        base = Some(String::new());
                    }
                }
            }
        }
        let wanted = match &base {
            Some(base) => {
                let tail = prefix.join("::");
                join_module(base, &tail).trim_end_matches("::").to_owned()
            }
            None => prefix.join("::"),
        };
        for ((candidate_module, candidate), defs) in &self.functions {
            if candidate != name {
                continue;
            }
            let hit = if base.is_some() {
                candidate_module == &wanted
            } else {
                module_matches(candidate_module, &wanted)
                    || candidate_module == &join_module(module, &wanted)
            };
            if hit {
                found.extend(defs.iter());
            }
        }
        found
    }
}

/// Everything reachable from `start` (transitively), as `(reason, via)` pairs.
fn reach(index: &Index, start_module: &str, start_file: &Path, scan: &BodyScan) -> Reach {
    let mut reached = Reach::default();
    reached.blocking.extend(scan.blocking.iter().cloned());
    reached.long_locks.extend(scan.long_locks.iter().cloned());
    reached.roots.extend(scan.main_roots.iter().map(|root| {
        (
            start_module.to_owned(),
            start_file.to_path_buf(),
            root.clone(),
        )
    }));
    let mut pending: Vec<(String, PathBuf, Vec<String>)> = scan
        .calls
        .iter()
        .map(|call| {
            (
                start_module.to_owned(),
                start_file.to_path_buf(),
                call.clone(),
            )
        })
        .collect();
    let mut seen: BTreeSet<(String, String, usize)> = BTreeSet::new();
    while let Some((module, file, call)) = pending.pop() {
        for definition in index.resolve(&module, &file, &call) {
            let name = call.last().cloned().unwrap_or_default();
            let key = (
                definition.module.clone(),
                name.clone(),
                definition.body.stmts.len(),
            );
            if !seen.insert(key) {
                continue;
            }
            for item in &definition.scan.blocking {
                reached.blocking.insert(format!("{item} (via {name})"));
            }
            for lock in &definition.scan.long_locks {
                reached.long_locks.insert(format!("{lock} (via {name})"));
            }
            for root in &definition.scan.main_roots {
                reached.roots.push((
                    definition.module.clone(),
                    definition.file.clone(),
                    root.clone(),
                ));
            }
            for next in &definition.scan.calls {
                pending.push((
                    definition.module.clone(),
                    definition.file.clone(),
                    next.clone(),
                ));
            }
        }
    }
    reached
}

#[derive(Default)]
struct Reach {
    blocking: BTreeSet<String>,
    long_locks: BTreeSet<String>,
    /// UI-thread closures found in the body or in the functions it reaches.
    roots: Vec<(String, PathBuf, BodyScan)>,
}

/// Violations of the UI-thread rules for every `run_on_main`-style closure in
/// `scan` and in everything it reaches (nested hops included).
fn main_root_violations(
    index: &Index,
    label: &str,
    module: &str,
    file: &Path,
    scan: &BodyScan,
) -> Vec<String> {
    let mut violations = Vec::new();
    let mut work = reach(index, module, file, scan).roots;
    let mut processed = 0;
    while let Some((root_module, root_file, root)) = work.pop() {
        processed += 1;
        if processed > 64 {
            break;
        }
        let reached = reach(index, &root_module, &root_file, &root);
        if !reached.blocking.is_empty() {
            violations.push(format!(
                "{label}: a closure handed to the UI thread reaches blocking primitives: {:?}",
                reached.blocking
            ));
        }
        if !reached.long_locks.is_empty() {
            violations.push(format!(
                "{label}: a closure handed to the UI thread takes a lock that workers hold across window calls: {:?}",
                reached.long_locks
            ));
        }
        work.extend(reached.roots);
    }
    violations
}

fn all_commands(index: &Index) -> Vec<&CommandFn> {
    index.commands.iter().collect()
}

#[test]
fn every_tauri_command_is_registered_and_every_entry_resolves() {
    let index = build_index();
    let commands = all_commands(&index);
    let mut by_name: BTreeMap<&str, Vec<&CommandFn>> = BTreeMap::new();
    for command in &commands {
        by_name.entry(&command.name).or_default().push(command);
    }
    let entries = inventory();
    let registered: BTreeSet<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    let defined: BTreeSet<&str> = by_name.keys().copied().collect();
    let unregistered: Vec<_> = defined.difference(&registered).collect();
    assert!(
        unregistered.is_empty(),
        "#[tauri::command] functions missing from ipc/commands.json (or dead and to be deleted): {unregistered:?}"
    );
    let missing: Vec<_> = registered.difference(&defined).collect();
    assert!(
        missing.is_empty(),
        "commands.json entries without a #[tauri::command] function: {missing:?}"
    );
    for entry in &entries {
        let declared_module = entry
            .path
            .rsplit_once("::")
            .map(|(module, _)| module)
            .unwrap_or("");
        let definitions = &by_name[entry.name.as_str()];
        assert!(
            definitions
                .iter()
                .any(|command| command.module == declared_module),
            "{}: declared path {} does not match its definition module(s) {:?}",
            entry.name,
            entry.path,
            definitions
                .iter()
                .map(|command| command.module.as_str())
                .collect::<Vec<_>>()
        );
        // cfg-twin definitions (windows / non-windows) must agree on async-ness.
        let kinds: BTreeSet<bool> = definitions.iter().map(|command| command.is_async).collect();
        assert_eq!(
            kinds.len(),
            1,
            "{}: cfg twins disagree on async",
            entry.name
        );
    }
}

#[test]
fn thread_classification_matches_the_function_kind() {
    let index = build_index();
    let entries: BTreeMap<String, Entry> = inventory()
        .into_iter()
        .map(|entry| (entry.name.clone(), entry))
        .collect();
    let mut problems = Vec::new();
    for command in all_commands(&index) {
        let entry = &entries[&command.name];
        if command.is_async {
            if entry.thread != "async" {
                problems.push(format!(
                    "{} is an async fn but commands.json says {}",
                    command.name, entry.thread
                ));
            }
            if !command.scan.awaits {
                problems.push(format!(
                    "{}: an async command without an await still runs its body on the runtime thread; make it a main-thread command or await run_blocking",
                    command.name
                ));
            }
        } else {
            if entry.thread != "main" {
                problems.push(format!(
                    "{} is a synchronous command (runs on the UI thread) and must be classified main with a reason",
                    command.name
                ));
            }
            let reason = entry.reason.as_deref().unwrap_or("");
            if !["window-geometry:", "in-memory:", "timing-critical:"]
                .iter()
                .any(|category| reason.starts_with(category))
            {
                problems.push(format!(
                    "{}: missing or uncategorized main-thread reason",
                    command.name
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Violations for one command, per the rules in the module docs.
fn command_violations(index: &Index, command: &CommandFn, blocking_exempt: bool) -> Vec<String> {
    let reached = reach(index, &command.module, &command.file, &command.scan);
    let mut violations = Vec::new();
    if command.is_async {
        // An async body may take quick state locks, but not the long-held ones,
        // and must not run blocking primitives outside an offload closure.
        if !reached.blocking.is_empty() && !blocking_exempt {
            violations.push(format!(
                "{}: async body runs blocking primitives outside run_blocking: {:?}",
                command.name, reached.blocking
            ));
        }
    } else {
        if !reached.blocking.is_empty() && !blocking_exempt {
            violations.push(format!(
                "{}: main-thread body reaches blocking primitives: {:?}",
                command.name, reached.blocking
            ));
        }
        if !reached.long_locks.is_empty() {
            violations.push(format!(
                "{}: main-thread body takes a lock that workers hold across window calls: {:?}",
                command.name, reached.long_locks
            ));
        }
    }
    violations
}

#[test]
fn ui_thread_closures_never_block_or_take_worker_held_locks() {
    let index = build_index();
    let mut violations = Vec::new();
    for ((module, name), definitions) in &index.functions {
        for definition in definitions {
            violations.extend(main_root_violations(
                &index,
                &format!("{module}::{name}"),
                &definition.module,
                &definition.file,
                &definition.scan,
            ));
        }
    }
    violations.sort();
    violations.dedup();
    assert!(
        violations.is_empty(),
        "closures passed to run_on_main/hop_to_main run on the UI thread:\n{}",
        violations.join("\n")
    );
}

#[test]
fn command_bodies_respect_their_thread_class() {
    let index = build_index();
    let entries: BTreeMap<String, Entry> = inventory()
        .into_iter()
        .map(|entry| (entry.name.clone(), entry))
        .collect();
    let mut violations = Vec::new();
    for command in all_commands(&index) {
        let entry = &entries[&command.name];
        let exempt = entry
            .blocking_exempt
            .as_deref()
            .is_some_and(|why| !why.trim().is_empty());
        let found = command_violations(&index, command, exempt);
        let reached = reach(&index, &command.module, &command.file, &command.scan);
        violations.extend(found);
        if reached.blocking.is_empty() && entry.blocking_exempt.is_some() && !command.is_async {
            violations.push(format!(
                "{}: stale blocking_exempt (no blocking primitive reachable any more)",
                command.name
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "command bodies break the thread policy; move blocking work behind run_blocking and never take worker-held locks on the UI thread:\n{}",
        violations.join("\n")
    );
}

#[test]
fn inventory_is_sorted_unique_and_main_entries_carry_reasons() {
    let entries = inventory();
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "commands.json must stay sorted by name");
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len(), "duplicate command names");
    for entry in &entries {
        assert_eq!(
            entry.path.rsplit("::").next(),
            Some(entry.name.as_str()),
            "{}: name must equal the last path segment",
            entry.name
        );
        match entry.thread.as_str() {
            "async" => assert!(
                entry.reason.is_none(),
                "{}: async needs no reason",
                entry.name
            ),
            "main" => assert!(
                entry
                    .reason
                    .as_deref()
                    .is_some_and(|reason| !reason.trim().is_empty()),
                "{}: main needs a reason",
                entry.name
            ),
            other => panic!("{}: unknown thread class {other}", entry.name),
        }
    }
}

// ---- the scanner itself -------------------------------------------------

fn fixture_index(files: &[(&str, &str)]) -> Index {
    let mut index = Index::default();
    for (module, text) in files {
        scan_source_text(
            &mut index,
            text,
            module,
            Path::new(&format!("fixture/{module}.rs")),
        );
    }
    index
}

fn fixture_violations(files: &[(&str, &str)], command: &str) -> Vec<String> {
    let index = fixture_index(files);
    let command = index
        .commands
        .iter()
        .find(|candidate| candidate.name == command)
        .expect("fixture command");
    command_violations(&index, command, false)
}

#[test]
fn scanner_follows_cross_module_calls_and_use_aliases() {
    let violations = fixture_violations(
        &[
            (
                "a",
                r#"
                use crate::b::open_file;
                #[tauri::command]
                pub fn via_alias() { open_file(); }
                #[tauri::command]
                pub fn via_path() { crate::b::open_file(); }
                #[tauri::command]
                pub fn via_suffix() { b::open_file(); }
                "#,
            ),
            ("b", "pub fn open_file() { let _ = std::fs::read(\"x\"); }"),
        ],
        "via_alias",
    );
    assert_eq!(violations.len(), 1, "{violations:?}");
    for command in ["via_path", "via_suffix"] {
        let files = [
            (
                "a",
                r#"
                #[tauri::command]
                pub fn via_path() { crate::b::open_file(); }
                #[tauri::command]
                pub fn via_suffix() { b::open_file(); }
                "#,
            ),
            ("b", "pub fn open_file() { let _ = std::fs::read(\"x\"); }"),
        ];
        assert_eq!(fixture_violations(&files, command).len(), 1, "{command}");
    }
}

#[test]
fn scanner_keeps_same_named_helpers_in_different_modules_apart() {
    // The old file-wide bare-name index would have confused these two `helper`s.
    let files = [(
        "m",
        r#"
        mod imp {
            pub fn helper() { let _ = std::fs::read("x"); }
        }
        mod other {
            pub fn helper() {}
        }
        #[tauri::command]
        pub fn clean() { other::helper(); }
        #[tauri::command]
        pub fn dirty() { imp::helper(); }
        "#,
    )];
    assert!(fixture_violations(&files, "clean").is_empty());
    assert_eq!(fixture_violations(&files, "dirty").len(), 1);
}

#[test]
fn scanner_scans_every_cfg_twin_of_a_helper() {
    let files = [(
        "m",
        r#"
        #[cfg(windows)]
        mod imp { pub fn helper() { let _ = std::fs::read("x"); } }
        #[cfg(not(windows))]
        mod imp { pub fn helper() {} }
        #[tauri::command]
        pub fn command() { imp::helper(); }
        "#,
    )];
    assert_eq!(fixture_violations(&files, "command").len(), 1);
}

#[test]
fn scanner_flags_worker_held_locks_on_the_main_thread_only() {
    let files = [(
        "m",
        r#"
        fn native_lane() -> &'static std::sync::Mutex<()> { todo!() }
        fn take() { let _lane = native_lane().lock(); }
        #[tauri::command]
        pub fn on_main() { take(); }
        #[tauri::command]
        pub async fn on_worker() {
            run_blocking("x", move || { take(); Ok(()) }).await;
        }
        "#,
    )];
    let main = fixture_violations(&files, "on_main");
    assert_eq!(main.len(), 1, "{main:?}");
    assert!(main[0].contains("native_lane"));
    assert!(fixture_violations(&files, "on_worker").is_empty());
}

#[test]
fn scanner_flags_async_bodies_that_block_outside_offload_closures() {
    let files = [(
        "m",
        r#"
        #[tauri::command]
        pub async fn bad() { let _ = std::fs::read("x"); work().await; }
        #[tauri::command]
        pub async fn good() {
            run_blocking("x", move || { let _ = std::fs::read("x"); Ok(()) }).await;
        }
        #[tauri::command]
        pub async fn hop() {
            run_on_main(&app, "x", move || { let _ = std::fs::read("x"); Ok(()) }).await;
        }
        "#,
    )];
    assert_eq!(fixture_violations(&files, "bad").len(), 1);
    assert!(fixture_violations(&files, "good").is_empty());
    assert!(fixture_violations(&files, "hop").is_empty());
}

#[test]
fn scanner_flags_untimed_win32_waits_and_input_attach_on_the_main_thread() {
    let files = [(
        "m",
        r#"
        #[tauri::command]
        pub fn attach() { AttachThreadInput(1, 2, true); }
        #[tauri::command]
        pub fn wait() { WaitForSingleObject(h, 0xFFFF_FFFF); }
        #[tauri::command]
        pub fn fine() { SetForegroundWindow(h); }
        "#,
    )];
    assert_eq!(fixture_violations(&files, "attach").len(), 1);
    assert_eq!(fixture_violations(&files, "wait").len(), 1);
    assert!(fixture_violations(&files, "fine").is_empty());
}

#[test]
fn scanner_treats_run_on_main_closures_as_main_thread_roots() {
    let files = [(
        "m",
        r#"
        fn native_lane() -> &'static std::sync::Mutex<()> { todo!() }
        pub async fn hops() {
            run_on_main(&app, "x", move || {
                let _lane = native_lane().lock();
                let _ = std::fs::read("x");
                Ok(())
            }).await;
        }
        pub async fn clean() {
            run_on_main(&app, "x", move || Ok(())).await;
        }
        "#,
    )];
    let index = fixture_index(&files);
    let violations_for = |name: &str| {
        let definition = &index.functions[&("m".to_owned(), name.to_owned())][0];
        main_root_violations(
            &index,
            name,
            &definition.module,
            &definition.file,
            &definition.scan,
        )
    };
    let hops = violations_for("hops");
    assert_eq!(hops.len(), 2, "{hops:?}");
    assert!(violations_for("clean").is_empty());
}

#[test]
fn scanner_resolves_impl_associated_functions() {
    let files = [(
        "m",
        r#"
        struct Store;
        impl Store {
            fn load() { let _ = std::fs::read("x"); }
        }
        #[tauri::command]
        pub fn command() { Store::load(); }
        "#,
    )];
    assert_eq!(fixture_violations(&files, "command").len(), 1);
}
