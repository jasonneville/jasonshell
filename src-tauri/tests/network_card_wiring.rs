//! Network card window: Rust-side wiring contracts (source-text and JSON level, no Win32). The `network-card` window is a
//! click-through, non-activating, PURE VIEW the top bar fills with a finished model: no data command, no feed except the
//! theme, no closing motion, no backdrop. These tests pin where each piece must be registered so ACL, lazy-window policy
//! and events cannot drift. Model validation: `network_card_model.rs`. Geometry: `network_card_placement.rs`.
//! RED until `src-tauri/src/network_card.rs` and its registrations exist.
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};

const LABEL: &str = "network-card";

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
fn the_module_its_pure_model_and_the_renderer_files_exist_and_main_declares_the_module() {
    for file in [
        "src/network_card.rs",
        "src/network_card/model.rs",
        "../src/components/NetworkCardSurface.svelte",
        "../src/components/NetworkCardSurface.css",
    ] {
        assert!(root().join(file).exists(), "{file}");
    }
    assert!(
        read("src/main.rs")
            .lines()
            .any(|line| line.trim() == "mod network_card;"),
        "main.rs declares `mod network_card;`"
    );
}

#[test]
fn show_and_hide_are_top_bar_only_async_commands_on_the_decided_module_path() {
    let show = command("show_network_card");
    assert_eq!(show.windows, vec!["top-bar".to_string()]);
    assert_eq!(show.path, "network_card::show_network_card");
    assert_eq!(show.thread.as_deref(), Some("async"));
    let hide = command("hide_network_card");
    assert_eq!(
        hide.windows,
        vec!["top-bar".to_string()],
        "the card cannot hide itself: it is a pure view"
    );
    assert_eq!(hide.path, "network_card::hide_network_card");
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
fn the_card_may_do_the_handshake_follow_the_theme_feed_fit_itself_and_relay_hover_and_nothing_else()
{
    for name in [
        "surface_ready",
        "subscribe_state",
        "ack_state",
        "unsubscribe_state",
        "fit_network_card",
        "relay_shell_event",
    ] {
        assert!(
            windows_of(name).contains(LABEL),
            "`{name}` must be callable from network-card"
        );
    }
    for name in [
        "show_network_card",
        "hide_network_card",
        "get_network_details",
        "surface_closed_ack",
        "get_backdrop_status",
        "show_island_panel",
        "hide_island_panel",
    ] {
        assert!(
            !windows_of(name).contains(LABEL),
            "`{name}` must NOT be callable from network-card"
        );
    }
    // No command at all beyond the handshake/feed ones, the height fit and the hover relay.
    let held: Vec<String> = commands()
        .into_iter()
        .filter(|entry| entry.windows.iter().any(|w| w == LABEL))
        .map(|entry| entry.name)
        .collect();
    let mut held_sorted = held.clone();
    held_sorted.sort();
    assert_eq!(
        held_sorted,
        [
            "ack_state",
            "fit_network_card",
            "relay_shell_event",
            "subscribe_state",
            "surface_ready",
            "unsubscribe_state"
        ]
    );
}

#[test]
fn get_network_details_stays_top_bar_only() {
    assert_eq!(
        command("get_network_details").windows,
        vec!["top-bar".to_string()]
    );
}

#[test]
fn the_card_is_not_backdrop_eligible() {
    let eligible = read("src/backdrop/policy.rs");
    assert!(
        !const_list(&eligible, "ELIGIBLE_LABELS").contains(LABEL),
        "network-card is not backdrop-eligible"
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
fn the_card_is_admitted_to_no_topic_but_ui_state_and_never_sees_network_data() {
    // Every topic row (inline lists and const-referenced ones such as BARS) lives in topics.rs, so the card label may
    // appear there exactly once: inside the UI_STATE_WINDOWS list (theme only).
    let source = compact(&read("src/state_feed/topics.rs"));
    let marker = "constUI_STATE_WINDOWS:&[&str]=&[";
    let start = source.find(marker).expect("UI_STATE_WINDOWS const") + marker.len();
    let end = start
        + source[start..]
            .find(']')
            .expect("UI_STATE_WINDOWS list end");
    let needle = "\"network-card\"";
    let hits: Vec<usize> = source.match_indices(needle).map(|(at, _)| at).collect();
    assert_eq!(
        hits.len(),
        1,
        "network-card must appear in topics.rs only once (UI_STATE_WINDOWS): {hits:?}"
    );
    assert!(
        hits[0] >= start && hits[0] < end,
        "the only mention must be inside UI_STATE_WINDOWS"
    );
    // Spot-check the data topics by name (inline rows only; const rows are covered by the count above).
    for private in [
        "system-status",
        "media",
        "settings",
        "stack-pins",
        "speech-status",
        "notification-center",
    ] {
        assert!(
            !topic_row(private).contains(LABEL),
            "{private} must not admit the card"
        );
    }
    assert_eq!(
        topic_row("system-status"),
        set(&["island-panel", "top-bar"])
    );
}

#[test]
fn the_card_has_its_own_minimal_generated_capability() {
    let capability = capability(LABEL);
    assert_eq!(capability.windows, vec![LABEL.to_owned()]);
    let held = permissions(LABEL);
    for permission in [
        "allow-surface-ready",
        "allow-subscribe-state",
        "allow-ack-state",
        "allow-unsubscribe-state",
        "allow-fit-network-card",
        "allow-relay-shell-event",
    ] {
        assert!(
            held.iter().any(|p| p == permission),
            "network-card must allow {permission}: {held:?}"
        );
    }
    for forbidden in [
        "allow-show-network-card",
        "allow-hide-network-card",
        "allow-get-network-details",
        "allow-surface-closed-ack",
        "allow-get-backdrop-status",
    ] {
        assert!(
            !held.iter().any(|p| p == forbidden),
            "network-card capability must not hold {forbidden}"
        );
    }
    assert!(
        !held
            .iter()
            .any(|p| p.ends_with(":default") || p.contains("emit")),
        "{held:?}"
    );
}

#[test]
fn the_top_bar_capability_can_show_hide_and_read_details() {
    let held = permissions("top-bar");
    for permission in [
        "allow-show-network-card",
        "allow-hide-network-card",
        "allow-get-network-details",
    ] {
        assert!(
            held.iter().any(|p| p == permission),
            "top-bar must allow {permission}"
        );
    }
}

#[test]
fn the_window_is_registered_to_listen_to_its_own_open_event_only() {
    let windows: serde_json::Value =
        serde_json::from_str(&read("ipc/windows.json")).expect("windows.json parses");
    let entry = windows.get(LABEL).expect("windows.json lists network-card");
    let core: Vec<&str> = entry["core"]
        .as_array()
        .expect("core list")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(core.contains(&"core:event:allow-listen"));
    assert!(core.contains(&"core:event:allow-unlisten"));
    assert!(
        !core
            .iter()
            .any(|p| p.contains("emit") || p.contains("window:")),
        "{core:?}"
    );
}

#[test]
fn both_events_are_in_the_contracts_inventory_and_have_constants() {
    let source = read("src/contracts.rs");
    assert!(source.contains("NETWORK_CARD_OPEN = \"network-card:open\""));
    assert!(source.contains("NETWORK_CARD_CLOSED = \"network-card:closed\""));
    assert!(
        source.matches("\"network-card:open\"").count() >= 2,
        "open is in the constants and the stable-name table"
    );
    assert!(
        source.matches("\"network-card:closed\"").count() >= 2,
        "closed is in the constants and the stable-name table"
    );
    assert!(
        source.contains("pub const NETWORK_CARD: &str = \"network-card\""),
        "surface label constant"
    );
    assert!(
        source.matches("\"network-card\"").count() >= 2,
        "listed in the surface table and the test inventory"
    );
}

#[test]
fn the_window_is_lazy_idle_torn_down_never_prewarmed_and_has_no_closing_motion() {
    let lazy = read("src/lazy_windows/policy.rs");
    assert!(
        const_list(&lazy, "LAZY_LABELS").contains(LABEL),
        "LAZY_LABELS"
    );
    assert!(
        const_list(&lazy, "IDLE_TEARDOWN_LABELS").contains(LABEL),
        "stateless: the top bar pushes the whole card model in every show, so a hidden card is rebuilt on demand"
    );
    assert!(
        !lazy.contains("PREWARM_LABELS"),
        "a hover card is never prewarmed"
    );
    let hide = read("src/surface_hide/policy.rs");
    assert!(
        !const_list(&hide, "PARTICIPANTS").contains(LABEL),
        "hides at once: no closing motion"
    );
}

#[test]
fn show_network_card_is_an_ordered_show_so_a_racing_hide_wins() {
    let source = read("src/lazy_windows.rs");
    assert!(
        compact(&source).contains("(\"show_network_card\",\"network-card\")"),
        "ORDERED_SHOWS lists show_network_card"
    );
}

#[test]
fn shell_windows_declares_the_label_the_size_and_a_transparent_shadowless_fixed_lazy_spec() {
    let source = read("src/shell_windows.rs");
    assert!(source.contains("pub const NETWORK_CARD_LABEL: &str = \"network-card\";"));
    assert!(source.contains("pub const NETWORK_CARD_WIDTH_LOGICAL: f64 = 316.0;"));
    assert!(source.contains("pub const NETWORK_CARD_HEIGHT_LOGICAL: f64 = 360.0;"));
    let all = source.split("ALL_LABELS").nth(1).expect("ALL_LABELS");
    let all: String = all.split("];").next().unwrap().to_owned();
    assert!(
        all.contains("NETWORK_CARD_LABEL"),
        "ALL_LABELS lists the card"
    );
    let spec_at = source
        .find("label: NETWORK_CARD_LABEL,")
        .expect("LAZY_SPECS entry for the card");
    let spec: String = source[spec_at..].chars().take(420).collect();
    let spec = compact(&spec);
    assert!(spec.contains("transparent:true"), "{spec}");
    assert!(spec.contains("shadow:false"), "{spec}");
    assert!(
        !spec.contains("resizable"),
        "LazySpec.resizable is gone: every lazy window is built non-resizable, {spec}"
    );
}

#[test]
fn the_non_activating_style_helper_is_shared_with_the_card() {
    let source = read("src/shell_windows.rs");
    // The speech-indicator helper makes the window click-through (WS_EX_TRANSPARENT); the card must stay hoverable, so it
    // gets its own non-activating style that never sets the transparent flag.
    assert!(
        source.contains("pub(crate) fn apply_nonactivating_card_style"),
        "shell_windows.rs gains a pub(crate) apply_nonactivating_card_style for the hoverable card"
    );
    let body = fn_body(&source, "pub(crate) fn apply_nonactivating_card_style");
    assert!(
        body.contains("WS_EX_NOACTIVATE"),
        "never activated by a click"
    );
    assert!(body.contains("WS_EX_TOOLWINDOW"), "no taskbar button");
    assert!(
        !body.contains("WS_EX_TRANSPARENT"),
        "the card receives the pointer"
    );
}

#[test]
fn the_show_request_is_the_validated_model_type_with_the_camel_case_anchor_wire_names() {
    let model = compact(&read("src/network_card/model.rs"));
    assert!(model.contains("rename_all=\"camelCase\""));
    assert!(model.contains("deny_unknown_fields"));
    for field in ["anchor_left:f64", "anchor_width:f64", "card:NetworkCard"] {
        assert!(model.contains(field), "{field}");
    }
    let glue = read("src/network_card.rs");
    assert!(glue.contains("mod model;"));
    assert!(
        glue.contains("validate()"),
        "the handler validates before touching a window"
    );
}

#[test]
fn every_handler_is_an_async_specta_command_that_authorizes_its_caller() {
    let source = read("src/network_card.rs");
    for name in ["show_network_card", "hide_network_card"] {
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
fn the_card_is_shown_without_activation_and_receives_the_pointer() {
    let source = read("src/network_card.rs");
    assert!(
        source.contains("SW_SHOWNOACTIVATE"),
        "shown without activation"
    );
    assert!(
        !source.contains("set_ignore_cursor_events(true)"),
        "no longer click-through: the pointer may enter the card"
    );
    assert!(
        source.contains("set_ignore_cursor_events(false)"),
        "explicitly accepts cursor events"
    );
    assert!(
        !source.contains("WS_EX_TRANSPARENT"),
        "no transparent ex-style on the card"
    );
    assert!(
        !source.contains("apply_nonactivating_indicator_style"),
        "that helper is click-through"
    );
    assert!(
        source.contains("apply_nonactivating_card_style"),
        "no-activate ex-style without transparency"
    );
    assert!(
        !source.contains("set_focus"),
        "a hover card never takes focus"
    );
    assert!(
        !source.contains("SetForegroundWindow"),
        "a hover card never takes foreground"
    );
}

#[test]
fn placement_goes_through_anchored_rect_with_the_top_bars_outer_rect() {
    let source = read("src/network_card.rs");
    assert!(
        source.contains("anchored_rect"),
        "placement uses island_panel::placement::anchored_rect"
    );
    assert!(
        source.contains("outer_position") && source.contains("outer_size"),
        "the top bar's OUTER rect positions the card"
    );
    assert!(
        source.contains("NETWORK_CARD_MARGIN_LOGICAL: f64 = 2.0"),
        "own 2 px margin constant"
    );
    let placement = read("src/island_panel/placement.rs");
    assert!(
        placement.contains("pub fn anchored_rect"),
        "the size-parameterised placement lives with the island placement"
    );
}

#[test]
fn events_use_the_decided_targets_and_the_hide_path_reports_closed_to_the_top_bar() {
    let source = read("src/network_card.rs");
    assert!(source.contains("NETWORK_CARD_OPEN"));
    assert!(source.contains("NETWORK_CARD_CLOSED"));
    assert!(
        source.contains("TOP_BAR_LABEL"),
        "the closed event goes to the top bar"
    );
    assert!(
        source.contains("request_hide"),
        "hide goes through the shared surface_hide path"
    );
}

#[test]
fn the_shell_relayout_hides_a_visible_card_like_the_island_panel() {
    let source = read("src/shell_lifecycle/executor.rs");
    assert!(
        source.contains("NETWORK_CARD_LABEL"),
        "executor hides the card on relayout"
    );
}

#[test]
fn the_handlers_are_declared_through_the_inventory_path() {
    for name in ["show_network_card", "hide_network_card"] {
        assert_eq!(command(name).path, format!("network_card::{name}"));
        let source = read("src/network_card.rs");
        assert!(
            source.contains(&format!("pub async fn {name}"))
                || source.contains(&format!("pub fn {name}")),
            "{name} must be pub"
        );
    }
}

#[test]
fn the_card_never_logs_or_persists_network_text() {
    let source = read("src/network_card.rs");
    for banned in [
        "std::fs",
        "File::create",
        "OpenOptions",
        "fs::write",
        "println!",
        "dbg!",
    ] {
        assert!(!source.contains(banned), "must not contain {banned}");
    }
    for logging in [
        "log::info!",
        "log::debug!",
        "tracing::info!",
        "tracing::debug!",
    ] {
        // Logging the request would put the SSID/IP into the diagnostics file.
        assert!(
            !fn_body(&source, "fn show_network_card").contains(logging),
            "{logging} would log the SSID"
        );
    }
}

#[test]
fn every_hide_also_tells_the_card_window_so_stale_content_never_survives_to_the_next_show() {
    let source = read("src/network_card.rs");
    let compacted = compact(&source);
    assert!(
        compacted.contains("emit_to(TOP_BAR_LABEL,NETWORK_CARD_CLOSED"),
        "the top bar learns about every hide"
    );
    assert!(
        compacted.contains("emit_to(NETWORK_CARD_LABEL,NETWORK_CARD_CLOSED"),
        "the card window clears itself on every hide (emit in the shared after_hide closure, like island_panel)"
    );
    let hide = fn_body(&source, "fn hide_network_card_for");
    assert!(
        compact(&hide).contains("emit_to(NETWORK_CARD_LABEL,NETWORK_CARD_CLOSED"),
        "the card-targeted closed event belongs to hide_network_card_for's after_hide, not to a command-only path"
    );
}

#[test]
fn the_open_payload_is_emitted_before_the_window_is_shown_so_stale_content_never_flashes() {
    let source = read("src/network_card.rs");
    let body = fn_body(&source, "fn place_and_show");
    let open_at = body
        .find("NETWORK_CARD_OPEN")
        .expect("place_and_show emits the open event");
    let show_at = body
        .find("show_without_activation(")
        .expect("place_and_show shows the window");
    assert!(
        open_at < show_at,
        "emit NETWORK_CARD_OPEN (at {open_at}) before show_without_activation (at {show_at})"
    );
}

#[test]
fn the_nonactivating_style_is_applied_before_the_window_is_shown() {
    let source = read("src/network_card.rs");
    let body = fn_body(&source, "fn place_and_show");
    let style_at = body
        .find("apply_nonactivating_card_style")
        .expect("style applied");
    let show_at = body.find("show_without_activation(").expect("shown");
    assert!(style_at < show_at, "style first, then show");
}

#[test]
fn the_card_never_animates_its_hide() {
    let hide = read("src/surface_hide/policy.rs");
    assert!(
        const_list(&hide, "NEVER_ANIMATED").contains(LABEL),
        "NEVER_ANIMATED lists network-card"
    );
    assert!(!const_list(&hide, "PARTICIPANTS").contains(LABEL));
}

#[test]
fn fit_network_card_is_a_network_card_only_async_command_on_the_decided_path() {
    let fit = command("fit_network_card");
    assert_eq!(
        fit.windows,
        vec!["network-card".to_string()],
        "only the card sizes itself"
    );
    assert_eq!(fit.path, "network_card::fit_network_card");
    assert!(
        fit.thread.is_some(),
        "fit declares its thread (blocking pool, like resize_search_panel)"
    );
    let source = read("src/network_card.rs");
    let at = source
        .find("fn fit_network_card")
        .expect("fn fit_network_card");
    let before = &source[at.saturating_sub(160)..at];
    assert!(
        before.contains("#[tauri::command]") && before.contains("specta::specta"),
        "attributes"
    );
    assert!(
        fn_body(&source[at..], "fn fit_network_card").contains("authorize"),
        "authorizes its caller"
    );
    assert!(
        source.contains("pub async fn fit_network_card")
            || source.contains("pub fn fit_network_card"),
        "pub, registered through the inventory path"
    );
    assert!(
        source.contains("clamp_fit_height"),
        "the pure clamp validates and bounds the request"
    );
    assert!(
        !permissions("top-bar")
            .iter()
            .any(|p| p == "allow-fit-network-card"),
        "the bar cannot resize the card"
    );
}

#[test]
fn the_fit_request_is_the_strict_camel_case_model_type() {
    let model = compact(&read("src/network_card/model.rs"));
    assert!(model.contains("structFitNetworkCardRequest"));
    assert!(model.contains("height_logical:f64"));
    assert!(model.contains("pubconstFIT_MIN_HEIGHT_LOGICAL:f64=24.0"));
    assert!(model.contains("pubconstFIT_MAX_HEIGHT_LOGICAL:f64=360.0"));
}

#[test]
fn the_card_relays_hover_to_the_top_bar_only_through_the_shared_relay() {
    assert!(
        windows_of("relay_shell_event").contains(LABEL),
        "relay_shell_event admits the card"
    );
    let relay = read("src/ipc/relay.rs");
    let compacted = compact(&relay);
    assert!(
        compacted.contains("#[serde(rename=\"network-card:hover\")]"),
        "ShellRelayEvent variant named network-card:hover"
    );
    assert!(
        compacted.contains("ShellRelayEvent::NetworkCardHover("),
        "routed in the match"
    );
    let at = relay
        .find("ShellRelayEvent::NetworkCardHover(hover) =>")
        .expect("the NetworkCardHover arm");
    let arm: String = relay[at..].chars().take(420).collect();
    let arm = compact(&arm);
    assert!(
        arm.contains("require_source(caller,&[NETWORK_CARD],names::NETWORK_CARD_HOVER)"),
        "accepted only from network-card: {arm}"
    );
    assert!(
        arm.contains("targets:&[TOP_BAR]"),
        "delivered only to the top bar: {arm}"
    );
    assert!(
        compacted.contains("enumNetworkCardHoverState"),
        "closed enum state"
    );
    for variant in ["Enter", "Leave"] {
        assert!(compacted.contains(variant), "{variant}");
    }
    assert!(
        !compacted.contains("NetworkCardHoverState{Enter,Leave,Pin"),
        "no pin mode: a click does nothing"
    );
}

#[test]
fn the_hover_event_is_in_the_contracts_inventory() {
    let source = read("src/contracts.rs");
    assert!(source.contains("NETWORK_CARD_HOVER = \"network-card:hover\""));
    assert!(
        source.matches("\"network-card:hover\"").count() >= 2,
        "constants and the stable-name table"
    );
}

#[test]
fn the_last_fitted_height_is_remembered_so_a_hidden_fit_and_the_next_show_agree() {
    let source = read("src/network_card.rs");
    assert!(
        source.contains("FITTED_HEIGHT"),
        "module-level static FITTED_HEIGHT"
    );
    assert!(
        compact(&source).contains("staticFITTED_HEIGHT"),
        "declared as a static"
    );
    let fit = fn_body(&source, "fn fit_network_card");
    assert!(
        fit.contains("FITTED_HEIGHT"),
        "fit_network_card stores the fitted height"
    );
    assert!(fit.contains("set_size"), "and applies it to the window");
    let show = fn_body(&source, "fn place_and_show");
    assert!(
        show.contains("FITTED_HEIGHT"),
        "a fresh show reads the remembered height"
    );
    assert!(
        show.contains("show_height_physical"),
        "the pure helper decides the height"
    );
    assert!(
        show.contains("is_visible") || show.contains("IsWindowVisible"),
        "the visibility decides it"
    );
}

#[test]
fn fit_stores_the_height_before_any_hidden_or_absent_early_return() {
    let source = read("src/network_card.rs");
    let fit = fn_body(&source, "fn fit_network_card");
    let store_at = fit.find("FITTED_HEIGHT").expect("fit stores");
    for early in ["is_shown", "!visible", "is_visible"] {
        if let Some(at) = fit.find(early) {
            assert!(store_at < at, "FITTED_HEIGHT must be stored before the `{early}` check so a hidden card's fit is not lost");
        }
    }
    assert!(
        !compact(&fit).contains("if!is_shown{returnOk"),
        "fit no longer returns early when the card is hidden"
    );
}

#[test]
fn the_show_helper_is_a_pure_model_function() {
    // rustfmt may add a trailing comma before the closing parenthesis; the signature itself is what is pinned.
    let model = compact(&read("src/network_card/model.rs")).replace(",)", ")");
    assert!(model.contains("pubfnshow_height_physical(was_visible:bool,current:u32,remembered:Option<u32>,default:u32)->u32"));
}
