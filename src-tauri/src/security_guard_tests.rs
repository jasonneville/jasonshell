//! Structured security guards (`syn`, no regex over source text), following `ipc/inventory_guard_tests.rs` and
//! `reliability_guard_tests.rs`. They pin source-shape promises that no behaviour test can observe:
//!
//! * SEC-02: the Windows `main` drops the current directory from the DLL search order (`SetDllDirectoryW` with an
//!   empty string) before the Tauri builder or any helper-mode branch; `SetDefaultDllDirectories` is deliberately
//!   unused (in-process shell extensions); the Everything modules never derive trusted directories from
//!   `ProgramFiles`/`USERPROFILE` environment variables; Authenticode verification never uses network revocation;
//! * SEC-06: `RemoteProcess::for_window` verifies the Explorer owner before it calls `OpenProcess`;
//! * SEC-11: `build.rs` embeds `windows/app.manifest` through `WindowsAttributes::app_manifest`.
//!
//! Skipped on purpose (covered by behaviour tests): trust classification, signer pinning, load flags, the held-handle
//! load path (`everything_sec_tests`, `everything_review_tests`); tray owner verification (`system_tray::sec_tests`);
//! process-list masking and the critical-process kill gate (`process_manager::security_tests`,
//! `security_seam_tests`); diagnostics masking (`diagnostics::sec_tests`); the snip Escape hook scope
//! (`tests/fixtures/snipping_escape_hook_scope.rs`) and passive callback (`reliability_guard_tests`).
//!
//! Every guard is a pure function over a parsed `syn::File`; each has a self-test proving it fails on a bad snippet.
//! Known limits: paths and methods are matched by name, macros are not expanded (only their token text is seen).
use std::{fs, path::PathBuf};
use syn::visit::Visit;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn parse(rel_to_manifest: &str) -> syn::File {
    let path = manifest_dir().join(rel_to_manifest);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    syn::parse_file(&text)
        .unwrap_or_else(|error| panic!("{rel_to_manifest} does not parse: {error}"))
}

fn snippet(text: &str) -> syn::File {
    syn::parse_file(text).expect("snippet parses")
}

fn cfg_is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .is_ok_and(|meta| matches!(&meta, syn::Meta::Path(path) if path.is_ident("test")))
    })
}

fn cfg_target_os_windows(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr.parse_args::<syn::Meta>().is_ok_and(|meta| match meta {
                syn::Meta::NameValue(pair) if pair.path.is_ident("target_os") => {
                    matches!(&pair.value, syn::Expr::Lit(lit) if matches!(&lit.lit, syn::Lit::Str(text) if text.value() == "windows"))
                }
                _ => false,
            })
    })
}

fn item_attrs(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::Mod(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Static(item) => &item.attrs,
        syn::Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

/// Everything a guard looks at, in source order, from production (non-`cfg(test)`) code only.
#[derive(Default, Debug)]
struct Facts {
    /// Joined path of every path expression/type (`tauri::Builder::default`).
    paths: Vec<String>,
    /// Last segment of every path call and every method call, after its arguments (evaluation order).
    calls: Vec<String>,
    /// Every string literal value.
    lits: Vec<String>,
    /// `(macro path, token text)`.
    macros: Vec<(String, String)>,
}

impl<'ast> Visit<'ast> for Facts {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !cfg_is_test(item_attrs(item)) {
            syn::visit::visit_item(self, item);
        }
    }
    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.paths.push(
            path.segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"),
        );
        syn::visit::visit_path(self, path);
    }
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        syn::visit::visit_expr_call(self, call);
        if let syn::Expr::Path(path) = &*call.func {
            if let Some(last) = path.path.segments.last() {
                self.calls.push(last.ident.to_string());
            }
        }
    }
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        syn::visit::visit_expr_method_call(self, call);
        self.calls.push(call.method.to_string());
    }
    fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
        self.lits.push(lit.value());
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let path = mac
            .path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        self.macros.push((path, mac.tokens.to_string()));
        syn::visit::visit_macro(self, mac);
    }
}

fn facts_of_file(file: &syn::File) -> Facts {
    let mut facts = Facts::default();
    facts.visit_file(file);
    facts
}

/// Finds the production function `name` (a `cfg(windows)` free fn when `windows_only`, else a free fn or impl method).
struct FnFinder<'a> {
    name: &'a str,
    windows_only: bool,
    found: Vec<Facts>,
}

impl<'ast> Visit<'ast> for FnFinder<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !cfg_is_test(item_attrs(item)) {
            syn::visit::visit_item(self, item);
        }
    }
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if function.sig.ident == self.name
            && cfg_target_os_windows(&function.attrs) == self.windows_only
        {
            let mut facts = Facts::default();
            facts.visit_block(&function.block);
            self.found.push(facts);
        }
        syn::visit::visit_item_fn(self, function);
    }
    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        if function.sig.ident == self.name && !self.windows_only && !cfg_is_test(&function.attrs) {
            let mut facts = Facts::default();
            facts.visit_block(&function.block);
            self.found.push(facts);
        }
        syn::visit::visit_impl_item_fn(self, function);
    }
}

fn fn_facts(file: &syn::File, name: &str, windows_only: bool) -> Facts {
    let mut finder = FnFinder {
        name,
        windows_only,
        found: Vec::new(),
    };
    finder.visit_file(file);
    assert_eq!(
        finder.found.len(),
        1,
        "expected exactly one production fn {name}"
    );
    finder.found.remove(0)
}

fn position(items: &[String], wanted: impl Fn(&str) -> bool) -> Option<usize> {
    items.iter().position(|item| wanted(item))
}

// ---------------------------------------------------------------- SEC-02

/// Windows `main`: `SetDllDirectoryW(w!(""))` runs before the Tauri builder and any helper-mode branch.
fn dll_search_problems(main_file: &syn::File) -> Vec<String> {
    let facts = fn_facts(main_file, "main", true);
    let mut problems = Vec::new();
    if position(&facts.calls, |call| call == "SetDllDirectoryW").is_none() {
        return vec!["windows main never calls SetDllDirectoryW".into()];
    }
    let empty_arg = facts
        .macros
        .iter()
        .any(|(path, tokens)| path == "w" && tokens.trim() == "\"\"");
    if !empty_arg {
        problems.push("SetDllDirectoryW must receive w!(\"\")".into());
    }
    if facts.calls.first().map(String::as_str) != Some("SetDllDirectoryW") {
        problems.push("SetDllDirectoryW must be the first call in the windows main".into());
    }
    for (label, wanted) in [
        ("the Tauri builder", "Builder"),
        ("helper-mode branches", "volume_helper"),
    ] {
        let later = facts.paths.iter().position(|path| path.contains(wanted));
        let set_path = facts
            .paths
            .iter()
            .position(|path| path.ends_with("SetDllDirectoryW"));
        if let (Some(later), Some(set_path)) = (later, set_path) {
            if later < set_path {
                problems.push(format!("SetDllDirectoryW must run before {label}"));
            }
        }
    }
    problems
}

#[test]
fn windows_main_drops_the_current_directory_from_dll_search_before_other_startup() {
    assert_eq!(
        dll_search_problems(&parse("src/main.rs")),
        Vec::<String>::new()
    );
}

#[test]
fn set_default_dll_directories_stays_unused() {
    // Deliberate: it would break in-process shell extensions.
    for rel in ["src/main.rs", "src/search_sources/everything_ffi.rs"] {
        let facts = facts_of_file(&parse(rel));
        assert!(
            !facts
                .paths
                .iter()
                .any(|path| path.ends_with("SetDefaultDllDirectories")),
            "{rel} must not call SetDefaultDllDirectories"
        );
    }
}

fn env_derived_trust_problems(file: &syn::File, rel: &str) -> Vec<String> {
    let facts = facts_of_file(file);
    let is_env_name = |lit: &str| {
        let lit = lit.to_ascii_lowercase();
        lit == "programfiles" || lit == "programfiles(x86)" || lit == "userprofile"
    };
    let mut hits: Vec<String> = facts
        .lits
        .iter()
        .filter(|lit| is_env_name(lit))
        .cloned()
        .collect();
    // Macro bodies are not expanded (concat!, env!, option_env!, ...): scan their quoted tokens too.
    for (_, tokens) in &facts.macros {
        hits.extend(
            tokens
                .split('"')
                .skip(1)
                .step_by(2)
                .filter(|quoted| is_env_name(quoted))
                .map(str::to_string),
        );
    }
    hits.into_iter()
        .map(|lit| format!("{rel} must not read the {lit} environment variable"))
        .collect()
}

#[test]
fn everything_modules_never_derive_trusted_directories_from_environment_variables() {
    for rel in [
        "src/search_sources/everything_ffi.rs",
        "src/search_sources/everything_install.rs",
    ] {
        assert_eq!(
            env_derived_trust_problems(&parse(rel), rel),
            Vec::<String>::new()
        );
    }
}

#[test]
fn authenticode_verification_never_uses_network_revocation() {
    let facts = facts_of_file(&parse("src/search_sources/everything_ffi.rs"));
    let has = |name: &str| facts.paths.iter().any(|path| path.ends_with(name));
    assert!(
        has("WinVerifyTrust"),
        "signature gate must call WinVerifyTrust"
    );
    assert!(
        has("WTD_REVOKE_NONE"),
        "revocation must be explicitly disabled (no network traffic)"
    );
    assert!(!has("WTD_REVOKE_WHOLECHAIN"), "no whole-chain revocation");
    assert!(has("WINTRUST_ACTION_GENERIC_VERIFY_V2"));
}

// ---------------------------------------------------------------- SEC-06

fn verify_before_open_problems(file: &syn::File) -> Vec<String> {
    let facts = fn_facts(file, "for_window", false);
    let verify = position(&facts.calls, |call| call == "verify_tray_toolbar_owner");
    let open = position(&facts.calls, |call| call == "OpenProcess");
    match (verify, open) {
        (Some(verify), Some(open)) if verify < open => Vec::new(),
        (None, _) => vec!["for_window never verifies the toolbar owner".into()],
        (_, None) => vec!["for_window no longer opens the process (guard needs review)".into()],
        _ => vec!["verification must precede OpenProcess".into()],
    }
}

#[test]
fn tray_remote_process_verifies_explorer_ownership_before_opening_it() {
    assert_eq!(
        verify_before_open_problems(&parse("src/system_tray.rs")),
        Vec::<String>::new()
    );
}

// ---------------------------------------------------------------- SEC-11

fn manifest_wiring_problems(build_rs: &syn::File) -> Vec<String> {
    let facts = fn_facts(build_rs, "main", false);
    let windows_attributes = position(&facts.calls, |call| call == "windows_attributes");
    // The inner `WindowsAttributes::new().app_manifest(..)` is an argument, so it is recorded before its parent call.
    let app_manifest = facts.calls.iter().rposition(|call| call == "app_manifest");
    let embeds = facts
        .macros
        .iter()
        .any(|(path, tokens)| path == "include_str" && tokens.trim() == "\"windows/app.manifest\"");
    let mut problems = Vec::new();
    if windows_attributes.is_none() {
        problems.push("build.rs must call Attributes::windows_attributes".into());
    }
    if !matches!((app_manifest, windows_attributes), (Some(inner), Some(outer)) if inner < outer) {
        problems.push("build.rs must pass an app_manifest to WindowsAttributes".into());
    }
    if !embeds {
        problems.push("build.rs must embed include_str!(\"windows/app.manifest\")".into());
    }
    problems
}

#[test]
fn build_script_embeds_the_application_manifest() {
    assert_eq!(
        manifest_wiring_problems(&parse("build.rs")),
        Vec::<String>::new()
    );
}

// ---------------------------------------------------------------- self-tests

#[test]
fn guards_fail_on_bad_snippets_and_pass_on_good_ones() {
    let good_main = snippet(
        r#"#[cfg(target_os = "windows")] fn main() {
            { let _ = unsafe { SetDllDirectoryW(w!("")) }; }
            helper::volume_helper();
            tauri::Builder::default();
        }"#,
    );
    assert!(dll_search_problems(&good_main).is_empty());
    let late = snippet(
        r#"#[cfg(target_os = "windows")] fn main() {
            tauri::Builder::default();
            let _ = SetDllDirectoryW(w!(""));
        }"#,
    );
    assert!(!dll_search_problems(&late).is_empty());
    let loose =
        snippet(r#"#[cfg(target_os = "windows")] fn main() { SetDllDirectoryW(PCWSTR::null()); }"#);
    assert!(!dll_search_problems(&loose).is_empty());
    let missing =
        snippet(r#"#[cfg(target_os = "windows")] fn main() { tauri::Builder::default(); }"#);
    assert!(!dll_search_problems(&missing).is_empty());

    let env_read = snippet(r#"fn f() { std::env::var("ProgramFiles"); }"#);
    assert_eq!(env_derived_trust_problems(&env_read, "x").len(), 1);
    let macro_read = snippet(r#"fn f() { let _ = option_env!("USERPROFILE"); }"#);
    assert_eq!(env_derived_trust_problems(&macro_read, "x").len(), 1);
    let test_only = snippet(r#"#[cfg(test)] mod t { fn f() { std::env::var("USERPROFILE"); } }"#);
    assert!(env_derived_trust_problems(&test_only, "x").is_empty());

    let ordered =
        snippet("impl R { fn for_window() { verify_tray_toolbar_owner(h)?; OpenProcess(a); } }");
    assert!(verify_before_open_problems(&ordered).is_empty());
    let reversed =
        snippet("impl R { fn for_window() { OpenProcess(a); verify_tray_toolbar_owner(h)?; } }");
    assert!(!verify_before_open_problems(&reversed).is_empty());

    let wired = snippet(
        r#"fn main() { tauri_build::Attributes::new().windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows/app.manifest"))); }"#,
    );
    assert!(manifest_wiring_problems(&wired).is_empty());
    let unwired = snippet(r#"fn main() { tauri_build::Attributes::new(); }"#);
    assert!(!manifest_wiring_problems(&unwired).is_empty());
}
