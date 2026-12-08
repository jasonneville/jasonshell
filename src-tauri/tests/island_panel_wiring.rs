//! Island pill panel: Rust-side wiring contracts (source-text and JSON level, no Win32). They pin where each piece of
//! the new `island-panel` window must be registered so the commands, events, feed admissions, lazy-window policy,
//! closing-motion policy and backdrop policy cannot drift apart. Geometry: `island_panel_placement.rs`. Behaviour of
//! the renderer: tests/components/island-panel-surface.test.ts and tests/browser/specs/top-bar-island.spec.mjs.
//! RED until `src-tauri/src/island_panel.rs` and its registrations exist.
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};

const LABEL: &str = "island-panel";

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

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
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

fn windows_of(name: &str) -> BTreeSet<String> {
    command(name).windows.into_iter().collect()
}

fn capability(label: &str) -> Capability {
    serde_json::from_str(&read(&format!("capabilities/generated/{label}.json")))
        .unwrap_or_else(|_| panic!("{label} capability parses"))
}

fn permissions(label: &str) -> Vec<String> {
    capability(label)
        .permissions
        .iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

fn fn_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Items of `pub const NAME: &[&str] = &[ ... ];`, parsed from the real const (comments and docs never match).
fn const_list(source: &str, name: &str) -> BTreeSet<String> {
    let marker = format!("pub const {name}: &[&str] = &[");
    let at = source
        .find(&marker)
        .unwrap_or_else(|| panic!("`{marker}` not found"));
    let body = source[at + marker.len()..].split("];").next().unwrap();
    body.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .flat_map(|line| line.split(','))
        .map(|item| item.trim().trim_matches('"').to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_panel_module_and_its_pure_placement_exist_and_are_declared_in_main() {
    for file in ["src/island_panel.rs", "src/island_panel/placement.rs"] {
        assert!(root().join(file).exists(), "{file}");
    }
    assert!(
        read("src/main.rs")
            .lines()
            .any(|line| line.trim() == "mod island_panel;"),
        "main.rs declares `mod island_panel;`"
    );
}

#[test]
fn show_and_hide_are_registered_with_the_decided_windows_module_path_and_async_thread() {
    let show = command("show_island_panel");
    assert_eq!(show.windows, vec!["top-bar".to_string()]);
    assert_eq!(show.path, "island_panel::show_island_panel");
    assert_eq!(show.thread.as_deref(), Some("async"));
    let hide = command("hide_island_panel");
    assert_eq!(
        hide.windows,
        vec!["island-panel".to_string(), "top-bar".to_string()]
    );
    assert_eq!(hide.path, "island_panel::hide_island_panel");
    assert!(hide.thread.is_some(), "hide declares its thread");
}

#[test]
fn commands_json_stays_sorted_after_the_new_entries() {
    let names: Vec<String> = commands().into_iter().map(|e| e.name).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

#[test]
fn the_panel_may_use_the_feed_commands_and_the_closing_motion_handshake_but_not_open_itself() {
    for name in [
        "subscribe_state",
        "ack_state",
        "unsubscribe_state",
        "surface_ready",
        "surface_closed_ack",
    ] {
        assert!(
            windows_of(name).contains(LABEL),
            "`{name}` must be callable from island-panel"
        );
    }
    assert!(
        !windows_of("show_island_panel").contains(LABEL),
        "the panel cannot reopen itself"
    );
}

#[test]
fn the_panel_has_no_backdrop_so_it_may_not_query_it() {
    assert!(
        !windows_of("get_backdrop_status").contains(LABEL),
        "opaque flyout: no get_backdrop_status"
    );
    let eligible = read("src/backdrop/policy.rs");
    assert!(
        !const_list(&eligible, "ELIGIBLE_LABELS").contains(LABEL),
        "island-panel is not backdrop-eligible"
    );
}

#[test]
fn media_control_is_callable_from_the_bar_middle_click_and_the_panel_transport_buttons() {
    assert_eq!(
        windows_of("media_control"),
        set(&["island-panel", "top-bar"])
    );
    assert_eq!(
        command("media_control").path,
        "media_session::media_control"
    );
}

/// Window labels of one `TOPICS` row, order-insensitive.
fn topic_row(topic: &str) -> BTreeSet<String> {
    let source = compact(&read("src/state_feed/topics.rs"));
    let marker = format!("(\"{topic}\",&[");
    let at = source
        .find(&marker)
        .unwrap_or_else(|| panic!("TOPICS row `{topic}` not found"));
    source[at + marker.len()..]
        .split(']')
        .next()
        .unwrap()
        .split(',')
        .filter(|label| !label.is_empty())
        .map(|label| label.trim_matches('"').to_owned())
        .collect()
}

#[test]
fn media_and_system_status_admit_the_panel_in_the_topic_table_and_nothing_else_changed() {
    assert_eq!(topic_row("media"), set(&["island-panel", "top-bar"]));
    assert_eq!(
        topic_row("system-status"),
        set(&["island-panel", "top-bar"])
    );
    // D1: the panel's 32-bar waveform strip follows the live peak feed.
    assert_eq!(topic_row("audio-peak"), set(&["island-panel", "top-bar"]));
    // Notification text and the private topics stay out of the panel.
    assert_eq!(
        topic_row("notification-center"),
        set(&["notification-center", "top-bar"])
    );
    for private in ["stack-pins", "speech-status", "virtual-desktops"] {
        assert!(!topic_row(private).contains(LABEL), "{private}");
    }
}

#[test]
fn the_panel_has_its_own_generated_capability_with_the_handshake_and_closing_ack() {
    let capability = capability(LABEL);
    assert_eq!(capability.windows, vec![LABEL.to_owned()]);
    let held = permissions(LABEL);
    for permission in [
        "allow-surface-ready",
        "allow-surface-closed-ack",
        "allow-hide-island-panel",
        "allow-media-control",
        "allow-subscribe-state",
        "allow-ack-state",
        "allow-unsubscribe-state",
    ] {
        assert!(
            held.iter().any(|p| p.contains(permission)),
            "island-panel capability must allow {permission}: {held:?}"
        );
    }
    for forbidden in [
        "allow-show-island-panel",
        "allow-get-backdrop-status",
        // Weather state goes through its own narrow command; the generic UI-state writer stays out of the flyout.
        "allow-save-ui-state",
    ] {
        assert!(
            !held.iter().any(|p| p.contains(forbidden)),
            "island-panel capability must not hold {forbidden}"
        );
    }
}

#[test]
fn the_top_bar_capability_can_show_hide_and_control_media() {
    let held = permissions("top-bar");
    for permission in [
        "allow-show-island-panel",
        "allow-hide-island-panel",
        "allow-media-control",
    ] {
        assert!(
            held.iter().any(|p| p.contains(permission)),
            "top-bar must allow {permission}"
        );
    }
}

#[test]
fn the_window_is_registered_to_listen_to_its_own_open_and_closed_events() {
    let windows: serde_json::Value =
        serde_json::from_str(&read("ipc/windows.json")).expect("windows.json parses");
    let entry = windows.get(LABEL).expect("windows.json lists island-panel");
    let core: Vec<&str> = entry["core"]
        .as_array()
        .expect("core list")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(core.contains(&"core:event:allow-listen"));
    assert!(core.contains(&"core:event:allow-unlisten"));
}

#[test]
fn the_ui_state_feed_admits_the_panel_so_it_can_follow_the_theme() {
    let source = compact(&read("src/state_feed/topics.rs"));
    let marker = "constUI_STATE_WINDOWS:&[&str]=&[";
    let at = source.find(marker).expect("UI_STATE_WINDOWS const");
    let list: String = source[at + marker.len()..]
        .chars()
        .take_while(|c| *c != ']')
        .collect();
    assert!(
        list.contains("\"island-panel\""),
        "UI_STATE_WINDOWS: {list}"
    );
}

#[test]
fn both_events_are_in_the_contracts_inventory_and_have_constants() {
    let source = read("src/contracts.rs");
    assert!(source.contains("ISLAND_PANEL_OPEN = \"island-panel:open\""));
    assert!(source.contains("ISLAND_PANEL_CLOSED = \"island-panel:closed\""));
    // The stable-name table that pins the generated list.
    assert!(
        source.matches("\"island-panel:open\"").count() >= 2,
        "open is listed in the contract constants and the stable-name table"
    );
    assert!(
        source.matches("\"island-panel:closed\"").count() >= 2,
        "closed is listed in the contract constants and the stable-name table"
    );
}

#[test]
fn the_window_is_a_lazy_idle_teardown_closing_motion_participant() {
    let lazy = read("src/lazy_windows/policy.rs");
    assert!(
        const_list(&lazy, "LAZY_LABELS").contains(LABEL),
        "LAZY_LABELS"
    );
    assert!(
        const_list(&lazy, "IDLE_TEARDOWN_LABELS").contains(LABEL),
        "IDLE_TEARDOWN_LABELS"
    );
    assert!(
        !const_list(&lazy, "PREWARM_LABELS").contains(LABEL),
        "stateless flyouts are never prewarmed"
    );
    let hide = read("src/surface_hide/policy.rs");
    assert!(
        const_list(&hide, "PARTICIPANTS").contains(LABEL),
        "PARTICIPANTS"
    );
    assert!(
        !const_list(&hide, "NEVER_ANIMATED").contains(LABEL),
        "participants and never-animated lists stay disjoint"
    );
}

#[test]
fn show_island_panel_is_an_ordered_show_so_a_racing_hide_wins() {
    let source = read("src/lazy_windows.rs");
    assert!(
        compact(&source).contains("(\"show_island_panel\",\"island-panel\")"),
        "ORDERED_SHOWS lists show_island_panel"
    );
}

#[test]
fn the_show_request_carries_anchor_left_anchor_width_and_toggle_on_the_wire() {
    let source = compact(&read("src/island_panel.rs"));
    assert!(source.contains("rename_all=\"camelCase\""));
    for field in ["anchor_left:f64", "anchor_width:f64", "toggle:bool"] {
        assert!(source.contains(field), "{field}");
    }
}

#[test]
fn every_handler_is_an_async_specta_command_that_authorizes_its_caller() {
    let source = read("src/island_panel.rs");
    for name in ["show_island_panel", "hide_island_panel"] {
        let at = source
            .find(&format!("fn {name}"))
            .unwrap_or_else(|| panic!("fn {name}"));
        let before = &source[at.saturating_sub(160)..at];
        assert!(
            before.contains("#[tauri::command]") && before.contains("specta::specta"),
            "{name} attributes"
        );
        assert!(
            fn_body(&source[at..], &format!("fn {name}")).contains("authorize"),
            "{name} calls crate::ipc::policy::authorize"
        );
    }
}

#[test]
fn placement_goes_through_the_pure_function_not_inline_arithmetic() {
    let source = read("src/island_panel.rs");
    assert!(
        source.contains("mod placement;") && source.contains("placement::panel_rect"),
        "the glue calls placement::panel_rect with the top bar's outer rect"
    );
    assert!(
        source.contains("outer_position") && source.contains("outer_size"),
        "the top bar's OUTER rect (not the inner client rect) positions the panel"
    );
}

#[test]
fn the_panel_events_use_the_decided_targets() {
    let source = read("src/island_panel.rs");
    assert!(source.contains("island-panel:open") || source.contains("ISLAND_PANEL_OPEN"));
    assert!(source.contains("island-panel:closed") || source.contains("ISLAND_PANEL_CLOSED"));
    assert!(
        source.contains("TOP_BAR_LABEL"),
        "the closed event goes to the top bar"
    );
}

#[test]
fn the_handlers_are_registered_through_the_inventory_path_and_the_module_is_declared() {
    // Handlers are generated into the invoke handler from ipc/commands.json (`path`) by build.rs, so the inventory
    // path plus the `mod` declaration is the real registration.
    assert!(
        read("src/main.rs")
            .lines()
            .any(|line| line.trim() == "mod island_panel;"),
        "main.rs declares `mod island_panel;`"
    );
    for name in ["show_island_panel", "hide_island_panel"] {
        assert_eq!(command(name).path, format!("island_panel::{name}"));
        let source = read("src/island_panel.rs");
        assert!(
            source.contains(&format!("pub async fn {name}"))
                || source.contains(&format!("pub fn {name}")),
            "{name} must be a pub fn in island_panel.rs"
        );
    }
}

#[test]
fn the_panel_never_logs_or_persists_media_text() {
    let source = read("src/island_panel.rs");
    for banned in ["std::fs", "File::create", "OpenOptions", "fs::write"] {
        assert!(!source.contains(banned), "must not contain {banned}");
    }
}

/// Carousel + weather: the flyout is a fixed 380x600 logical window; the shell registry and the pure placement
/// geometry must agree, or the window is clipped / leaves a gap.
#[test]
fn the_shell_window_height_and_the_placement_height_agree_at_600() {
    let shell = read("src/shell_windows.rs");
    assert!(
        shell.contains("pub const ISLAND_PANEL_HEIGHT_LOGICAL: f64 = 600.0;"),
        "shell_windows.rs ISLAND_PANEL_HEIGHT_LOGICAL must be 600.0"
    );
    assert!(
        shell.contains("pub const ISLAND_PANEL_WIDTH_LOGICAL: f64 = 380.0;"),
        "shell_windows.rs ISLAND_PANEL_WIDTH_LOGICAL stays 380.0"
    );
    let placement = read("src/island_panel/placement.rs");
    assert!(
        placement.contains("pub const PANEL_HEIGHT_LOGICAL: f64 = 600.0;"),
        "placement.rs PANEL_HEIGHT_LOGICAL must be 600.0"
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// Pager + Wash: the pill pages the shared island page through its own narrow command and opens the panel on a tab.
// Topic / refresher wiring: `island_glance_topic.rs`; pure policy: `island_glance_policy.rs`.

/// Every non-test `.rs` file under `src/`, as `(relative path, text)`.
fn src_files() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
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
    let mut files = Vec::new();
    walk(&root().join("src"), &mut files);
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

fn set_island_page_body() -> String {
    let (_, source) = src_files()
        .into_iter()
        .find(|(_, text)| text.contains("pub async fn set_island_page"))
        .expect("a `pub async fn set_island_page` must exist under src/");
    let at = source.find("pub async fn set_island_page").unwrap();
    fn_body(&source[at..], "pub async fn set_island_page")
}

#[test]
fn set_island_page_is_a_top_bar_only_async_command_in_the_inventory() {
    let entry = command("set_island_page");
    assert_eq!(entry.windows, vec!["top-bar".to_string()]);
    assert_eq!(entry.thread.as_deref(), Some("async"));
    assert!(
        entry.path.ends_with("::set_island_page"),
        "path {}",
        entry.path
    );
    assert!(
        root()
            .join("permissions/autogenerated/set_island_page.toml")
            .exists(),
        "the generated permission file exists"
    );
}

#[test]
fn set_island_page_is_granted_to_the_top_bar_and_not_to_the_panel_or_the_weather_commands() {
    assert!(
        permissions("top-bar")
            .iter()
            .any(|p| p.contains("allow-set-island-page")),
        "top-bar must allow set_island_page"
    );
    assert!(
        !permissions(LABEL)
            .iter()
            .any(|p| p.contains("allow-set-island-page")),
        "the panel writes through save_weather_state, not set_island_page"
    );
    // The bar never fetches weather and never writes the weather section generically.
    for forbidden in [
        "allow-weather-forecast",
        "allow-weather-search-cities",
        "allow-save-weather-state",
    ] {
        assert!(
            !permissions("top-bar").iter().any(|p| p.contains(forbidden)),
            "top-bar must not hold {forbidden}"
        );
    }
    for name in [
        "weather_forecast",
        "weather_search_cities",
        "save_weather_state",
    ] {
        assert!(
            !windows_of(name).contains("top-bar"),
            "{name} stays closed to top-bar"
        );
    }
}

#[test]
fn set_island_page_authorizes_first_then_admits_the_mutation_and_writes_only_last_tab() {
    let body = set_island_page_body();
    let authorize = body
        .find("authorize")
        .expect("set_island_page calls crate::ipc::policy::authorize");
    let admit = body
        .find("admit_mutation")
        .expect("set_island_page admits the mutation like save_weather_state");
    assert!(
        authorize < admit,
        "authorize runs before admit_mutation (caller check first)"
    );
    assert!(
        body.contains("run_blocking_ipc"),
        "the store write runs on the blocking pool"
    );
    assert!(
        body.contains("UiStateSectionName::Weather"),
        "writes the `weather` section"
    );
    assert!(body.contains("last_tab"), "writes last_tab");
    assert!(
        body.contains("notify_changed"),
        "notifies the feed when the page changed"
    );
    assert!(
        body.contains("default") || body.contains("Default"),
        "creates the default weather state when the section is absent"
    );
    for untouched in [
        "cities",
        "units",
        "default_city_id",
        "active_city_id",
        "SearchUsage",
        "Preferences",
        "Themes",
    ] {
        assert!(
            !compact(&body).contains(&format!(".{untouched}=")),
            "set_island_page must never assign {untouched}"
        );
    }
    for other in [
        "Preferences",
        "Themes",
        "LauncherOrder",
        "ControlOrder",
        "SearchUsage",
        "SearchPanel",
    ] {
        assert!(
            !body.contains(&format!("UiStateSectionName::{other}")),
            "never the {other} section"
        );
    }
}

#[test]
fn the_show_request_carries_an_optional_tab_and_the_open_event_forwards_it() {
    let source = read("src/island_panel.rs");
    let compacted = compact(&source);
    assert!(
        compacted.contains("tab:Option<"),
        "ShowIslandPanelRequest gains `tab: Option<WeatherTab>`"
    );
    assert!(
        source.contains("request.tab") || source.contains("tab: request"),
        "place_and_show reads the requested tab"
    );
    assert!(
        !compacted.contains("ISLAND_PANEL_OPEN_EVENT,()"),
        "the open event no longer carries `()`: its payload holds the tab (null when absent)"
    );
    assert!(
        source.contains("serde::Serialize") || source.contains("Serialize"),
        "the open payload is a serialized struct"
    );
}

#[test]
fn the_generated_bindings_carry_the_tab_the_command_and_the_glance_type() {
    let bindings = fs::read_to_string(root().join("../src/ipc/bindings.ts"))
        .expect("bindings.ts")
        .replace("\r\n", "\n");
    let compacted = compact(&bindings);
    assert!(
        bindings.contains("\"set_island_page\": [\"top-bar\"]"),
        "COMMAND_WINDOWS[set_island_page]"
    );
    assert!(
        bindings.contains("setIslandPage"),
        "setIslandPage command wrapper"
    );
    assert!(
        compacted.contains("\"set_island_page\",{page}"),
        "invokes with {{ page }}"
    );
    assert!(
        compacted.contains("exporttypeShowIslandPanelRequest={")
            && compacted.contains("tab:WeatherTab|null"),
        "ShowIslandPanelRequest.tab: WeatherTab | null"
    );
    for field in [
        "page:WeatherTab",
        "units:WeatherUnits",
        "hasCity:boolean",
        "weather:IslandGlanceWeather|null",
    ] {
        assert!(compacted.contains(field), "IslandGlance carries {field}");
    }
    for field in [
        "cityName:string",
        "tempC:number",
        "weatherCode:number",
        "isDay:boolean",
        "fetchedAtMs:number",
    ] {
        assert!(
            compacted.contains(field),
            "the glance weather carries {field}"
        );
    }
}

// ---- resize_island_panel ---------------------------------------------------------------------------------------

#[test]
fn resize_island_panel_is_an_island_panel_only_main_thread_command_with_a_geometry_reason() {
    let resize = command("resize_island_panel");
    assert_eq!(
        resize.windows,
        vec![LABEL.to_owned()],
        "only the panel itself"
    );
    assert_eq!(resize.path, "island_panel::resize_island_panel");
    assert_eq!(resize.thread.as_deref(), Some("main"));
    let raw: serde_json::Value = serde_json::from_str(&read("ipc/commands.json")).unwrap();
    let entry = raw
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "resize_island_panel")
        .unwrap();
    assert!(
        entry["reason"]
            .as_str()
            .is_some_and(|reason| reason.starts_with("window-geometry:")),
        "a main-thread command carries a window-geometry reason"
    );
}

#[test]
fn resize_island_panel_is_granted_to_the_panel_capability_and_not_the_top_bar() {
    assert!(
        permissions(LABEL)
            .iter()
            .any(|p| p == "allow-resize-island-panel"),
        "island-panel capability allows allow-resize-island-panel"
    );
    assert!(
        !permissions("top-bar")
            .iter()
            .any(|p| p.contains("resize-island-panel")),
        "the top bar cannot resize the island panel"
    );
    let generated = read("permissions/autogenerated/resize_island_panel.toml");
    assert!(generated.contains("allow-resize-island-panel"));
    assert!(generated.contains("commands.allow = [\"resize_island_panel\"]"));
}

#[test]
fn resize_island_panel_is_a_sync_specta_command_that_authorizes_first_and_rejects_instead_of_clamping(
) {
    let source = read("src/island_panel.rs");
    let at = source
        .find("fn resize_island_panel")
        .expect("fn resize_island_panel");
    let before = &source[at.saturating_sub(160)..at];
    assert!(
        before.contains("#[tauri::command]") && before.contains("specta::specta"),
        "resize_island_panel attributes"
    );
    assert!(
        !source[at.saturating_sub(40)..at].contains("async"),
        "a main-thread command is a sync fn"
    );
    let body = fn_body(&source[at..], "fn resize_island_panel");
    let authorize = body.find("authorize").expect("authorizes the caller");
    assert!(
        body[..authorize].matches(';').count() <= 1,
        "authorize is among the first statements"
    );
    assert!(
        body.find("panel_size_in_range").is_some() && body.contains("IpcError::invalid"),
        "an out-of-range size is rejected with an invalid error"
    );
    assert!(
        compact(&body).contains("authorize(&window,\"resize_island_panel\")"),
        "authorizes under its own command name"
    );
}

#[test]
fn the_resize_request_is_camel_case_width_height_commit_and_the_commit_goes_through_admission() {
    let source = read("src/island_panel.rs");
    let compacted = compact(&source);
    assert!(compacted.contains("structResizeIslandPanelRequest{"));
    for field in ["width:u32", "height:u32", "commit:bool"] {
        assert!(compacted.contains(field), "{field}");
    }
    assert!(
        compacted.contains("graceful_exit::admit_mutation")
            && compacted.contains("commit_island_panel_size"),
        "the commit is admitted and saved by Rust"
    );
    assert!(
        compacted.contains("spawn_blocking"),
        "the save is off the UI thread"
    );
}

#[test]
fn the_commit_is_serialised_latest_wins_and_independent_of_the_geometry_step() {
    let source = read("src/island_panel.rs");
    let compacted = compact(&source);
    assert!(
        compacted.contains("fnqueue_size(") && compacted.contains("fnsave_latest("),
        "a latest-wins cell plus a save-lock guarded flush"
    );
    assert!(
        compacted.contains("island_panel_tests.rs"),
        "the queue has unit tests"
    );
    let body = compact(&fn_body(&source, "pub fn resize_island_panel"));
    assert!(
        !body.contains("bar_geometry(&app_handle)?") && !body.contains("apply_rect(&panel,rect)?"),
        "a geometry failure must not return before the commit"
    );
    let commit = body.find("commit_panel_size(").expect("commits");
    let returns_applied = body.rfind("applied").expect("returns the geometry result");
    assert!(
        commit < returns_applied,
        "commit runs before the geometry result is returned"
    );
}

#[test]
fn the_lazy_spec_stays_non_resizable_so_the_window_has_no_os_border() {
    let shell = read("src/shell_windows.rs");
    let at = shell
        .find("label: ISLAND_PANEL_LABEL")
        .expect("island spec");
    let spec = &shell[at..shell[at..].find('}').map_or(shell.len(), |end| at + end)];
    assert!(spec.contains("resizable: false"), "{spec}");
}

#[test]
fn the_island_panel_ui_state_section_is_declared_with_its_range_and_reader() {
    let source = read("src/ui_state.rs");
    for needle in [
        "IslandPanel",
        "fn validate_island_panel",
        "fn commit_island_panel_size",
        "fn saved_island_panel_size",
        "ui_state_island_panel_tests.rs",
    ] {
        assert!(source.contains(needle), "ui_state.rs must contain {needle}");
    }
    let shown = read("src/island_panel.rs");
    assert!(
        shown.contains("saved_island_panel_size") && shown.contains("cached_snapshot"),
        "show reads the saved size from the cached snapshot, never the disk"
    );
}

#[test]
fn the_island_panel_ui_state_section_is_in_the_renderer_section_list() {
    let source = fs::read_to_string(root().join("../src/lib/uiState.ts"))
        .expect("uiState.ts")
        .replace("\r\n", "\n");
    assert!(
        source.contains("'islandPanel'"),
        "UI_STATE_SECTIONS lists islandPanel"
    );
}
