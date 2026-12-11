//! Island News tab: Rust-side wiring contracts (source-text and JSON level, no network, no Win32). They pin where each
//! piece of the News backend must be registered so the six commands, their ACL, the fixed outlet allowlist, the privacy
//! rules and the unit-test wiring cannot drift apart. Behaviour: `src/news_tests.rs` and `src/ui_state_news_tests.rs`
//! (wired by the guards below); the renderer side is pinned by tests/newsWiring.test.mjs.
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

const LABEL: &str = "island-panel";
const COMMANDS: [&str; 8] = [
    "news_add_outlet",
    "news_article",
    "news_copy_link",
    "news_feed",
    "news_image",
    "news_open_original",
    "news_remove_outlet",
    "save_news_state",
];
/// Commands whose handler is a typed specta command (`news_image` is a raw byte response).
const SPECTA_COMMANDS: [&str; 7] = [
    "news_add_outlet",
    "news_article",
    "news_copy_link",
    "news_feed",
    "news_open_original",
    "news_remove_outlet",
    "save_news_state",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
    raw_response: Option<String>,
    note: Option<String>,
}

#[derive(Deserialize)]
struct Capability {
    windows: Vec<String>,
    permissions: Vec<serde_json::Value>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel))
        .unwrap_or_else(|_| panic!("{rel} must exist"))
        .replace("\r\n", "\n")
}

fn commands() -> Vec<Entry> {
    serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses")
}

fn command(name: &str) -> Entry {
    commands()
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("ipc/commands.json must list `{name}`"))
}

fn permission_ident(name: &str) -> String {
    format!("allow-{}", name.replace('_', "-"))
}

fn fn_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    rest[..end].to_string()
}

/// `src/news.rs` plus every file under `src/news/`, test files excluded: `(relative name, text)`.
fn news_sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
    }
    let mut files = vec![root().join("src/news.rs")];
    walk(&root().join("src/news"), &mut files);
    files
        .into_iter()
        .filter(|path| {
            !path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("_tests.rs") || n == "tests.rs")
        })
        .map(|path| {
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("{} must be readable", path.display()))
                .replace("\r\n", "\n");
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                text,
            )
        })
        .collect()
}

fn all_news_source() -> String {
    news_sources()
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line without its `//` comment. A `//` right after `:` belongs to a URL (`https://...`) and is kept.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b'/'
            && bytes[index + 1] == b'/'
            && (index == 0 || bytes[index - 1] != b':')
        {
            return &line[..index];
        }
        index += 1;
    }
    line
}

fn code_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(strip_comment)
}

// ---- registration -----------------------------------------------------------------------------

#[test]
fn the_eight_commands_are_registered_for_the_island_panel_only_as_async_news_commands() {
    for name in COMMANDS {
        let entry = command(name);
        assert_eq!(
            entry.windows,
            vec![LABEL.to_owned()],
            "{name}: island-panel only"
        );
        assert_eq!(entry.thread.as_deref(), Some("async"), "{name}: async");
        assert_eq!(entry.path, format!("news::{name}"), "{name}: path");
        assert!(
            entry.note.as_deref().is_some_and(|note| note.len() > 40),
            "{name}: carries a privacy note"
        );
    }
}

#[test]
fn commands_json_stays_sorted_with_the_news_entries_and_only_news_image_is_a_raw_response() {
    let all = commands();
    let names: Vec<String> = all.iter().map(|e| e.name.clone()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    for name in COMMANDS {
        let entry = all.iter().find(|e| e.name == name).unwrap();
        if name == "news_image" {
            assert!(
                entry
                    .raw_response
                    .as_deref()
                    .is_some_and(|text| !text.is_empty()),
                "news_image is a raw byte response"
            );
        } else {
            assert!(entry.raw_response.is_none(), "{name} is typed JSON");
        }
    }
}

#[test]
fn the_island_panel_holds_exactly_the_news_permissions_and_no_other_window_does() {
    let panel: Capability =
        serde_json::from_str(&read("capabilities/generated/island-panel.json")).unwrap();
    let held: Vec<String> = panel
        .permissions
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    for name in COMMANDS {
        let ident = permission_ident(name);
        assert!(
            held.iter().any(|p| p.contains(&ident)),
            "island-panel must allow {ident}: {held:?}"
        );
    }
    assert!(
        !held.iter().any(|p| p.contains("allow-save-ui-state")),
        "the flyout stays without the generic UI-state writer"
    );
    let dir = root().join("capabilities/generated");
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let capability: Capability = serde_json::from_str(&text).unwrap();
        if capability.windows == vec![LABEL.to_owned()] {
            continue;
        }
        for name in COMMANDS {
            assert!(
                !text.contains(&permission_ident(name)),
                "{} must not hold {}",
                path.display(),
                permission_ident(name)
            );
        }
    }
}

#[test]
fn the_generated_permission_files_exist_for_every_command() {
    for name in COMMANDS {
        let toml = read(&format!("permissions/autogenerated/{name}.toml"));
        assert!(
            toml.contains(&format!("identifier = \"{}\"", permission_ident(name))),
            "{name}"
        );
        assert!(
            toml.contains(&format!("commands.allow = [\"{name}\"]")),
            "{name}"
        );
    }
}

#[test]
fn the_generated_ts_bindings_expose_the_commands_and_the_wire_types_and_leave_the_raw_one_to_rawcommands(
) {
    let bindings = fs::read_to_string(root().join("../src/ipc/bindings.ts"))
        .expect("bindings.ts")
        .replace("\r\n", "\n");
    for (name, key) in [
        ("news_add_outlet", "newsAddOutlet"),
        ("news_remove_outlet", "newsRemoveOutlet"),
        ("news_article", "newsArticle"),
        ("news_copy_link", "newsCopyLink"),
        ("news_feed", "newsFeed"),
        ("news_image", "newsImage"),
        ("news_open_original", "newsOpenOriginal"),
        ("save_news_state", "saveNewsState"),
    ] {
        assert!(
            bindings.contains(&format!("{key}: \"{name}\"")),
            "COMMAND_NAMES.{key}"
        );
        assert!(
            bindings.contains(&format!("\"{name}\": [\"island-panel\"]")),
            "COMMAND_WINDOWS[{name}]"
        );
    }
    assert!(
        !bindings.contains("__TAURI_INVOKE<ArrayBuffer")
            && !bindings.contains("(\"news_image\", {"),
        "news_image has no generated wrapper"
    );
    for ty in [
        "NewsFeed",
        "NewsStory",
        "NewsCluster",
        "NewsOutlet",
        "NewsCustomOutlet",
        "NewsArticle",
        "NewsBlock",
        "NewsSpan",
        "NewsState",
        "NewsTopic",
        "IslandGlanceNews",
    ] {
        assert!(
            bindings.contains(&format!("export type {ty} ="))
                || bindings.contains(&format!("export interface {ty}")),
            "generated bindings must export {ty}"
        );
    }
    let raw = fs::read_to_string(root().join("../src/ipc/rawCommands.ts")).expect("rawCommands.ts");
    assert!(raw.contains("export function newsImage(") && raw.contains("COMMAND_NAMES.newsImage"));
}

#[test]
fn the_module_is_declared_and_every_handler_is_an_async_command_that_authorizes_first() {
    assert!(
        read("src/main.rs")
            .lines()
            .any(|line| line.trim() == "mod news;"),
        "main.rs declares `mod news;`"
    );
    let source = all_news_source();
    for name in COMMANDS {
        let marker = format!("pub async fn {name}");
        let at = source
            .find(&marker)
            .unwrap_or_else(|| panic!("`{marker}` must exist"));
        let before = &source[at.saturating_sub(200)..at];
        assert!(
            before.contains("#[tauri::command]"),
            "{name}: #[tauri::command]"
        );
        if SPECTA_COMMANDS.contains(&name) {
            assert!(
                before.contains("specta::specta"),
                "{name}: #[specta::specta]"
            );
        }
        let body = fn_body(&source[at..], &marker);
        let authorize = body
            .find("authorize(")
            .unwrap_or_else(|| panic!("{name} must call authorize"));
        assert!(
            body.contains(&format!("\"{name}\"")),
            "{name} authorizes by its own name"
        );
        for later in [
            "run_blocking_ipc",
            "run_blocking(",
            "admit_mutation",
            "while_running",
            ".await",
            "reqwest",
            "store_for_app",
            "validate",
            "story_ref",
            "touch(",
        ] {
            if let Some(position) = body.find(later) {
                assert!(
                    authorize < position,
                    "{name}: authorize must run before `{later}`"
                );
            }
        }
        // Every command refuses once the exit is accepted.
        assert!(
            body.contains("while_running") || body.contains("admit_mutation"),
            "{name} must refuse after the exit is accepted"
        );
    }
}

#[test]
fn save_news_state_is_a_guarded_mutation_that_writes_only_the_news_section() {
    let source = all_news_source();
    let body = fn_body(
        &source[source.find("pub async fn save_news_state").unwrap()..],
        "pub async fn save_news_state",
    );
    for needed in ["admit_mutation", "run_blocking_ipc", "expected_revision"] {
        assert!(body.contains(needed), "save_news_state must use {needed}");
    }
    assert!(
        source.contains("UiStateSectionName::News"),
        "writes the `news` section"
    );
    for other in [
        "Preferences",
        "Themes",
        "LauncherOrder",
        "ControlOrder",
        "SearchUsage",
        "SearchPanel",
        "IslandPanel",
        "PanelGeometry",
    ] {
        assert!(
            !source.contains(&format!("UiStateSectionName::{other}")),
            "the news module must never touch UiStateSectionName::{other}"
        );
    }
    // Weather is only ever read (the Local region comes from the saved default city), never written.
    for line in code_lines(&source) {
        if line.contains("UiStateSectionName::Weather") {
            assert!(
                !line.contains("save") && !line.contains("expected_revision"),
                "weather is read-only here: {line}"
            );
        }
    }
    assert!(
        !source.contains("save_ui_state") && !source.contains("save_weather_state"),
        "no generic or weather writer"
    );
}

#[test]
fn the_outlet_commands_are_guarded_mutations_that_never_take_a_url_from_the_renderer_except_the_typed_address(
) {
    let source = all_news_source();
    let add = fn_body(
        &source[source.find("pub async fn news_add_outlet").unwrap()..],
        "pub async fn news_add_outlet",
    );
    for needed in [
        "parse_feed_url",
        "admit_mutation",
        "run_blocking_ipc",
        "custom::probe",
        "edit_custom_outlets",
    ] {
        assert!(add.contains(needed), "news_add_outlet must use {needed}");
    }
    // The address is validated and probed before the write is admitted; the probe never runs inside the admission.
    assert!(add.find("custom::probe").unwrap() < add.find("admit_mutation").unwrap());
    assert!(
        add.contains("feed_url: String"),
        "the typed address is the only renderer input"
    );
    let remove = fn_body(
        &source[source.find("pub async fn news_remove_outlet").unwrap()..],
        "pub async fn news_remove_outlet",
    );
    for needed in [
        "admit_mutation",
        "run_blocking_ipc",
        "edit_custom_outlets",
        "clear_cache",
    ] {
        assert!(
            remove.contains(needed),
            "news_remove_outlet must use {needed}"
        );
    }
    assert!(
        !remove.contains("reqwest") && !remove.contains("fetch"),
        "removal never touches the network"
    );
    // save_news_state never lets the renderer write the list: the saved one is kept.
    assert!(
        source.contains("keep_saved_custom_outlets"),
        "apply_news_state keeps the saved custom outlets"
    );
    // The saved list is written only by those two commands through the revision-checked update.
    assert_eq!(
        source.matches("edit_custom_outlets(").count(),
        3,
        "the definition and the two commands, nothing else, write the list"
    );
}

#[test]
fn the_generic_ui_state_commands_cannot_write_the_news_section() {
    let ui_state = read("src/ui_state.rs");
    let refuse = fn_body(
        &ui_state[ui_state
            .find("pub(crate) fn refuse_rust_owned_section")
            .unwrap()..],
        "pub(crate) fn refuse_rust_owned_section",
    );
    assert!(
        refuse.contains("UiStateSectionName::News"),
        "refuse_rust_owned_section names the news section"
    );
    let save = fn_body(
        &ui_state[ui_state.find("pub async fn save_ui_state").unwrap()..],
        "pub async fn save_ui_state",
    );
    assert!(
        save.contains("refuse_rust_owned_section"),
        "save_ui_state refuses rust-owned sections"
    );
    let migrate = fn_body(
        &ui_state[ui_state
            .find("pub async fn migrate_ui_state_if_absent")
            .unwrap()..],
        "pub async fn migrate_ui_state_if_absent",
    );
    assert!(
        migrate.contains("request.news = None"),
        "migrate_ui_state_if_absent drops any news seed"
    );
}

#[test]
fn every_news_request_resolves_through_the_public_only_resolver_and_custom_hosts_follow_the_registrable_rule(
) {
    let source = all_news_source();
    assert!(
        source.contains(".dns_resolver(custom::resolver())"),
        "the client resolves names through the public-only resolver"
    );
    // A system or environment proxy resolves names itself and would bypass the resolver check.
    assert!(
        source.contains(".no_proxy()"),
        "the news client never uses a system or environment proxy"
    );
    let custom = news_sources()
        .into_iter()
        .find(|(name, _)| name == "custom.rs")
        .expect("news/custom.rs")
        .1;
    for needed in [
        "impl reqwest::dns::Resolve for PublicResolver",
        "fn is_blocked_ip",
        "fn registrable_domain",
        "THREE_LABEL_SUFFIXES",
    ] {
        assert!(custom.contains(needed), "custom.rs must contain {needed}");
    }
    assert!(
        !custom.contains("danger_accept"),
        "no certificate or hostname shortcuts"
    );
    let cargo = read("Cargo.toml");
    assert!(
        !cargo.contains("danger_accept_invalid"),
        "TLS verification stays on"
    );
}

#[test]
fn the_unit_test_files_are_wired_into_the_binary_so_they_actually_run() {
    let news = read("src/news.rs").replace(' ', "");
    assert!(
        news.contains("#[cfg(test)]\n#[path=\"news_tests.rs\"]\nmodtests;"),
        "news.rs must include src/news_tests.rs under #[cfg(test)] #[path = \"news_tests.rs\"] mod tests;"
    );
    let ui_state = read("src/ui_state.rs").replace(' ', "");
    assert!(
        ui_state.contains("#[cfg(test)]\n#[path=\"ui_state_news_tests.rs\"]\nmodnews_tests;"),
        "ui_state.rs must include src/ui_state_news_tests.rs under #[cfg(test)] #[path = \"ui_state_news_tests.rs\"] mod news_tests;"
    );
    assert!(
        news.contains("#[cfg(test)]
#[path=\"news_custom_tests.rs\"]
modcustom_tests;"),
        "news.rs must include src/news_custom_tests.rs under #[cfg(test)] #[path = \"news_custom_tests.rs\"] mod custom_tests;"
    );
    for file in [
        "src/news_tests.rs",
        "src/ui_state_news_tests.rs",
        "src/news_custom_tests.rs",
    ] {
        assert!(read(file).contains("#[test]"), "{file} holds tests");
    }
}

#[test]
fn the_ui_state_store_knows_the_news_section_and_the_weather_tab_accepts_news() {
    let ui_state = read("src/ui_state.rs");
    for needle in [
        "News,",
        "MAX_NEWS_BYTES",
        "fn validate_news",
        "UiStateSectionName::News => validate_news(value)",
        "\"media\" | \"weather\" | \"news\"",
    ] {
        assert!(
            ui_state.contains(needle),
            "ui_state.rs must contain `{needle}`"
        );
    }
    let weather = read("src/weather.rs");
    assert!(
        weather.contains("pub enum WeatherTab {\n    Media,\n    Weather,\n    News,\n}"),
        "WeatherTab gains News"
    );
    assert!(
        !command("save_ui_state").windows.contains(&LABEL.to_owned()),
        "save_ui_state stays closed to island-panel"
    );
}

#[test]
fn the_island_glance_carries_the_news_field_filled_from_the_cache_without_fetching() {
    let glance = read("src/island_glance.rs");
    assert!(glance.contains("pub news: Option<IslandGlanceNews>"));
    assert!(glance.contains("crate::news::glance_candidates()"));
    assert!(glance.contains("pub(crate) fn news_changed"));
    // The glance reads the cache only: the news module's glance entry point never touches the network.
    let source = all_news_source();
    let body = fn_body(
        &source[source.find("pub(crate) fn glance_candidates").unwrap()..],
        "pub(crate) fn glance_candidates",
    );
    for banned in ["fetch", "reqwest", ".await", "block_on"] {
        assert!(
            !body.contains(banned),
            "glance_candidates must not use {banned}"
        );
    }
    let news_changed = fn_body(
        &glance[glance.find("pub(crate) fn news_changed").unwrap()..],
        "pub(crate) fn news_changed",
    );
    assert!(!news_changed.contains("fetch") && !news_changed.contains("block_on"));
    let policy = read("src/island_glance/policy.rs");
    assert!(policy.contains("GLANCE_NEWS_HEADLINE_MAX_CHARS: usize = 120"));
    assert!(policy.contains("GLANCE_NEWS_OUTLET_MAX_CHARS: usize = 40"));
}

// ---- hosts, limits, privacy ---------------------------------------------------------------------

#[test]
fn outlet_urls_live_only_in_outlets_rs_and_are_all_https() {
    for (name, text) in news_sources() {
        for line in code_lines(&text) {
            let mut rest = line;
            while let Some(at) = rest.find("http") {
                let tail = &rest[at..];
                if let Some(after) = tail.strip_prefix("http://") {
                    // Only the bare scheme of an upgrade check may mention plain http.
                    assert!(
                        name != "outlets.rs" && (after.starts_with('"') || after.starts_with('{')),
                        "plain http is forbidden: {name}: {line}"
                    );
                } else if let Some(after) = tail.strip_prefix("https://") {
                    if name != "outlets.rs" {
                        assert!(
                            after.starts_with('"') || after.starts_with('{'),
                            "no outlet URL outside outlets.rs: {name}: {line}"
                        );
                    }
                }
                rest = &tail[4..];
            }
        }
    }
    let outlets = news_sources()
        .into_iter()
        .find(|(name, _)| name == "outlets.rs")
        .unwrap()
        .1;
    assert!(
        outlets.matches("https://").count() >= 20,
        "the allowlist names the feeds"
    );
}

#[test]
fn the_client_has_a_timeout_caps_a_same_host_redirect_policy_a_fixed_user_agent_and_never_prints_urls(
) {
    let source = all_news_source();
    let compact: String = source
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    assert!(compact.contains("Duration::fromsecs(8)"), "8 s timeout");
    assert!(
        compact.contains("Duration::fromsecs(5)"),
        "5 s connect timeout"
    );
    assert!(compact.contains("512*1024"), "512 KiB feed cap");
    assert!(compact.contains("3*1024*1024"), "3 MiB article cap");
    assert!(
        compact.contains("constMAXIMAGEBYTES:usize=3*1024*1024;"),
        "3 MiB image cap"
    );
    assert!(compact.contains("64*1024"), "64 KiB favicon cap");
    assert!(source.contains("https_only(true)"), "https only");
    assert!(source.contains("redirect"), "explicit redirect policy");
    assert!(source.contains("MAX_REDIRECTS: usize = 3"));
    assert!(
        source.contains("JasonShell/") && source.contains("(island news)"),
        "fixed user agent"
    );
    assert!(
        source.contains("without_url"),
        "reqwest errors drop their URL"
    );
    assert!(
        !source.contains("cookie_store") && !source.contains("cookie_provider"),
        "no cookie store"
    );
}

#[test]
fn nothing_is_logged_or_persisted_that_carries_a_url_a_title_an_id_or_a_timing() {
    let source = all_news_source();
    for banned in [
        "std::fs",
        "File::create",
        "OpenOptions",
        "fs::write",
        "println!",
        "eprintln!",
        "dbg!",
        "tracing::",
        "log::",
        "info!(",
        "warn!(",
        "error!(",
        "debug!(",
        "trace!(",
    ] {
        for line in code_lines(&source) {
            assert!(
                !line.contains(banned),
                "the news module must not contain `{banned}`: {line}"
            );
        }
    }
    // A clock is allowed for exactly one thing: the story-finding time budget of the reader (never measured or stored).
    for (name, text) in news_sources() {
        for line in code_lines(&text) {
            if line.contains("Instant::now") {
                assert!(
                    name == "reader.rs"
                        && (line.contains("deadline") || line.contains("CONTENT_BUDGET")),
                    "only reader.rs's content budget may read the clock: {name}: {line}"
                );
            }
        }
    }
}

#[test]
fn xml_documents_with_a_dtd_are_rejected_and_html_is_never_passed_through() {
    let feed = news_sources()
        .into_iter()
        .find(|(name, _)| name == "feed.rs")
        .unwrap()
        .1;
    assert!(feed.contains("Event::DocType(_) => return Err(NewsError::BadResponse)"));
    let reader = news_sources()
        .into_iter()
        .find(|(name, _)| name == "reader.rs")
        .unwrap()
        .1;
    for banned in ["inner_html", "html()", "outer_html"] {
        assert!(
            !reader.contains(banned),
            "the reader emits typed blocks, never {banned}"
        );
    }
}

#[test]
fn the_csp_still_allows_no_remote_origin_for_images_or_connections() {
    let config: serde_json::Value = serde_json::from_str(&read("tauri.conf.json")).unwrap();
    let security = &config["app"]["security"];
    for key in ["csp", "devCsp"] {
        let csp = security[key]
            .as_str()
            .unwrap_or_else(|| panic!("{key} is a string"));
        for directive in csp.split(';') {
            let directive = directive.trim();
            if directive.starts_with("img-src") || directive.starts_with("connect-src") {
                assert!(
                    !directive.contains("https:") && !directive.contains("http:")
                        || directive.contains("http://ipc.localhost")
                        || directive.contains("http://icon.localhost"),
                    "{key}: {directive}"
                );
                for forbidden in [
                    "bbc",
                    "npr.org",
                    "guardian",
                    "guim",
                    "arstechnica",
                    "theverge",
                    "nasa",
                    "espn",
                    "*",
                ] {
                    assert!(
                        !directive.contains(forbidden),
                        "{key}: {directive} names {forbidden}"
                    );
                }
            }
        }
    }
}
