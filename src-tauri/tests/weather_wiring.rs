//! Island weather tab: Rust-side wiring contracts (source-text and JSON level, no network, no Win32). They pin where each
//! piece of the Open-Meteo backed weather feature must be registered so the three commands, their ACL, the fixed
//! provider hosts, the privacy rules and the unit-test wiring cannot drift apart. Behaviour: `src/weather_tests.rs` and
//! `src/ui_state_weather_tests.rs` (wired by the guards below), the renderer in tests/components/island-weather-*.test.ts
//! and tests/browser/specs/island-carousel.spec.mjs. RED until `src-tauri/src/weather.rs` and its registrations exist.
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

const LABEL: &str = "island-panel";
const COMMANDS: [&str; 3] = [
    "weather_search_cities",
    "weather_forecast",
    "save_weather_state",
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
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

/// `src/weather.rs` plus every file under `src/weather/` (the module may be split), test files excluded.
fn weather_sources() -> Vec<(String, String)> {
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
    let mut files = vec![root().join("src/weather.rs")];
    walk(&root().join("src/weather"), &mut files);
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
            (path.display().to_string(), text)
        })
        .collect()
}

fn all_weather_source() -> String {
    weather_sources()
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
fn the_three_commands_are_registered_for_the_island_panel_only_as_async_weather_commands() {
    for name in COMMANDS {
        let entry = command(name);
        assert_eq!(
            entry.windows,
            vec![LABEL.to_owned()],
            "{name}: island-panel only"
        );
        assert_eq!(entry.thread.as_deref(), Some("async"), "{name}: async");
        assert_eq!(entry.path, format!("weather::{name}"), "{name}: path");
    }
}

#[test]
fn commands_json_stays_sorted_with_the_weather_entries() {
    let names: Vec<String> = commands().into_iter().map(|e| e.name).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

#[test]
fn the_island_panel_holds_exactly_the_three_weather_permissions_and_no_other_window_does() {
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
fn the_generated_ts_bindings_expose_the_commands_to_the_island_panel_and_the_wire_types() {
    let bindings = fs::read_to_string(root().join("../src/ipc/bindings.ts"))
        .expect("bindings.ts")
        .replace("\r\n", "\n");
    for (name, key) in [
        ("weather_search_cities", "weatherSearchCities"),
        ("weather_forecast", "weatherForecast"),
        ("save_weather_state", "saveWeatherState"),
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
    for ty in ["WeatherCity", "WeatherForecast", "WeatherState"] {
        assert!(
            bindings.contains(&format!("export type {ty} ="))
                || bindings.contains(&format!("export interface {ty}")),
            "generated bindings must export {ty}"
        );
    }
}

#[test]
fn the_module_is_declared_and_every_handler_is_an_async_specta_command_that_authorizes_first() {
    assert!(
        read("src/main.rs")
            .lines()
            .any(|line| line.trim() == "mod weather;"),
        "main.rs declares `mod weather;`"
    );
    let source = all_weather_source();
    for name in COMMANDS {
        let marker = format!("pub async fn {name}");
        let at = source
            .find(&marker)
            .unwrap_or_else(|| panic!("`{marker}` must exist"));
        let before = &source[at.saturating_sub(200)..at];
        assert!(
            before.contains("#[tauri::command]") && before.contains("specta::specta"),
            "{name}: #[tauri::command] #[specta::specta]"
        );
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
            "admit_mutation",
            ".await",
            "reqwest",
            "store_for_app",
            "validate",
        ] {
            if let Some(position) = body.find(later) {
                assert!(
                    authorize < position,
                    "{name}: authorize must run before `{later}`"
                );
            }
        }
    }
}

#[test]
fn save_weather_state_is_a_guarded_mutation_that_writes_only_the_weather_section() {
    let source = all_weather_source();
    let body = fn_body(
        &source[source.find("pub async fn save_weather_state").unwrap()..],
        "pub async fn save_weather_state",
    );
    for needed in ["admit_mutation", "run_blocking_ipc", "expected_revision"] {
        assert!(
            body.contains(needed),
            "save_weather_state must use {needed}"
        );
    }
    assert!(
        source.contains("UiStateSectionName::Weather"),
        "writes the `weather` section"
    );
    for other in [
        "Preferences",
        "Themes",
        "LauncherOrder",
        "ControlOrder",
        "SearchUsage",
        "SearchPanel",
    ] {
        assert!(
            !source.contains(&format!("UiStateSectionName::{other}")),
            "weather.rs must never touch UiStateSectionName::{other}"
        );
    }
}

#[test]
fn the_unit_test_files_are_wired_into_the_binary_so_they_actually_run() {
    let weather = read("src/weather.rs").replace(' ', "");
    assert!(
        weather.contains("#[cfg(test)]\n#[path=\"weather_tests.rs\"]\nmodtests;")
            || weather.contains("#[cfg(test)]\n#[path=\"weather_tests.rs\"]\nmodweather_tests;"),
        "weather.rs must include src/weather_tests.rs under #[cfg(test)] #[path = \"weather_tests.rs\"] mod tests;"
    );
    let ui_state = read("src/ui_state.rs").replace(' ', "");
    assert!(
        ui_state.contains("#[cfg(test)]\n#[path=\"ui_state_weather_tests.rs\"]\nmodweather_tests;"),
        "ui_state.rs must include src/ui_state_weather_tests.rs under #[cfg(test)] #[path = \"ui_state_weather_tests.rs\"] mod weather_tests;"
    );
}

// ---- provider hosts, limits, privacy ----------------------------------------------------------

#[test]
fn only_the_three_fixed_open_meteo_https_hosts_appear_in_the_weather_module() {
    let source = all_weather_source();
    let allowed = [
        "https://geocoding-api.open-meteo.com",
        "https://api.open-meteo.com",
        "https://air-quality-api.open-meteo.com",
    ];
    for host in allowed {
        assert!(source.contains(host), "{host} must be used");
    }
    for line in code_lines(&source) {
        let mut rest = line;
        while let Some(at) = rest.find("http") {
            let tail = &rest[at..];
            if tail.starts_with("http://") {
                panic!("plain http is forbidden: {line}");
            }
            if tail.starts_with("https://") {
                assert!(
                    allowed.iter().any(|host| tail.starts_with(host)),
                    "unexpected host in: {line}"
                );
            }
            rest = &tail[4..];
        }
    }
}

#[test]
fn the_client_has_a_timeout_a_response_cap_a_same_host_redirect_policy_and_never_prints_urls() {
    let source = all_weather_source();
    let compact: String = source
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    assert!(compact.contains("Duration::fromsecs(8)"), "8 s timeout");
    assert!(
        compact.contains("512*1024") || compact.contains("524288"),
        "512 KiB response cap"
    );
    assert!(source.contains("redirect"), "explicit redirect policy");
    assert!(
        source.contains("https_only")
            || source.contains("https_only(true)")
            || source.contains("\"https\""),
        "https only"
    );
    assert!(
        source.contains("without_url"),
        "reqwest errors drop their URL (it carries coordinates / the query)"
    );
}

#[test]
fn nothing_is_logged_or_persisted_that_carries_the_query_or_the_coordinates() {
    let source = all_weather_source();
    for banned in [
        "std::fs",
        "File::create",
        "OpenOptions",
        "fs::write",
        "println!",
        "eprintln!",
        "dbg!",
    ] {
        assert!(
            !source.contains(banned),
            "weather module must not contain {banned}"
        );
    }
    for line in code_lines(&source) {
        let logs = ["info!(", "warn!(", "error!(", "debug!(", "trace!(", "log::"]
            .iter()
            .any(|m| line.contains(m));
        if logs {
            for secret in [
                "query",
                "latitude",
                "longitude",
                "lat,",
                "lon,",
                "url",
                "coordinates",
            ] {
                assert!(!line.contains(secret), "log line leaks `{secret}`: {line}");
            }
        }
    }
}

#[test]
fn the_ui_state_store_knows_the_weather_section_and_the_panel_keeps_no_generic_writer() {
    let ui_state = read("src/ui_state.rs");
    assert!(ui_state.contains("Weather"), "UiStateSectionName::Weather");
    assert!(
        ui_state.contains("MAX_WEATHER_BYTES"),
        "the section byte cap is a named const"
    );
    let entry = command("save_ui_state");
    assert!(
        !entry.windows.contains(&LABEL.to_owned()),
        "save_ui_state stays closed to island-panel"
    );
    let topics = read("src/state_feed/topics.rs");
    assert!(
        topics.contains("island-panel"),
        "the ui-state feed topic already admits the panel"
    );
}
