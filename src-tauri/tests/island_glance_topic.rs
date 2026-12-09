//! `island-glance` feed topic wiring + privacy contract (RED until the topic and `src/island_glance.rs` ship).
//!
//! Source-text level (the hub and sources are crate-private in a binary crate), like `audio_peak_topic.rs`.
//! Pure policy: `island_glance_policy.rs`. Per-window inventory: `state_feed_acl.rs` (slice11). Page command and the
//! open-event tab: `island_panel_wiring.rs`.
//!
//! Contract: `src/island_glance.rs` declares `mod policy;` (file `src/island_glance/policy.rs`) and is declared in
//! `main.rs` as `mod island_glance;`. `StateTopic::IslandGlance` has wire name `island-glance`, a 2 KiB frame cap, and its
//! demand change starts/stops the 15-minute weather refresher. Payload `IslandGlance` is camelCase, specta-typed.
use std::fs;
use std::path::PathBuf;

fn read(relative: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative))
        .unwrap_or_else(|_| panic!("{relative} must exist"))
        .replace("\r\n", "\n")
}

fn fn_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let open = start + source[start..].find('{').expect("fn body");
    let mut depth = 0usize;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return source[start..open + offset + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unterminated `{signature}`");
}

fn code_only(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_state_topic_enum_has_island_glance_with_a_two_kib_frame_cap() {
    let state = read("src/state_feed/mod.rs");
    assert!(
        state.contains("IslandGlance,"),
        "StateTopic needs an IslandGlance variant"
    );
    let all_start = state
        .find("pub const ALL: [StateTopic;")
        .expect("StateTopic::ALL");
    let all_end = all_start + state[all_start..].find("];").expect("end of ALL");
    assert!(
        state[all_start..all_end].contains("StateTopic::IslandGlance"),
        "StateTopic::ALL must list IslandGlance"
    );
    let name = fn_body(&state, "pub const fn name(self)");
    assert!(
        name.contains("StateTopic::IslandGlance => \"island-glance\""),
        "wire name must be kebab-case `island-glance`"
    );
    let cap = fn_body(&state, "const fn max_frame_bytes(self)");
    let arm = cap
        .lines()
        .find(|line| line.contains("StateTopic::IslandGlance") && line.contains("=>"))
        .unwrap_or_else(|| {
            panic!("max_frame_bytes needs its own `StateTopic::IslandGlance => N` arm")
        });
    let value = arm
        .split("=>")
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(',')
        .trim();
    let bytes: usize = match value.split_once('*') {
        Some((n, unit)) => {
            n.trim().parse::<usize>().expect("number") * unit.trim().parse::<usize>().expect("unit")
        }
        None => value.parse().expect("literal byte cap"),
    };
    assert_eq!(bytes, 2048, "the glance frame is capped at 2 KiB");
}

#[test]
fn the_inventory_row_authorises_exactly_the_island_panel_and_the_top_bar() {
    let topics = read("src/state_feed/topics.rs");
    assert!(
        topics.contains("(\"island-glance\", &[\"island-panel\", \"top-bar\"])"),
        "inventory entry must authorise exactly the island panel and the top bar"
    );
}

#[test]
fn the_module_is_wired_with_a_pure_policy_submodule() {
    let main = read("src/main.rs");
    assert!(
        main.lines().any(|line| line.trim() == "mod island_glance;"),
        "main.rs declares `mod island_glance;`"
    );
    let module = read("src/island_glance.rs");
    assert!(
        module.contains("mod policy;"),
        "island_glance.rs declares `mod policy;`"
    );
    let policy = read("src/island_glance/policy.rs");
    for pure in [
        "pub fn choose_city",
        "pub fn glance_is_fresh",
        "pub fn build_glance",
    ] {
        assert!(policy.contains(pure), "policy.rs exposes `{pure}`");
    }
    for forbidden in ["crate::", "tauri", "windows::", "tokio", "reqwest", "serde"] {
        assert!(
            !code_only(&policy).contains(forbidden),
            "policy.rs is std only (found `{forbidden}`)"
        );
    }
}

#[test]
fn the_payload_is_a_camel_case_specta_type_with_the_decided_fields() {
    let module = read("src/island_glance.rs");
    let compacted: String = module.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(compacted.contains("rename_all=\"camelCase\""));
    assert!(compacted.contains("specta::Type"));
    assert!(compacted.contains("structIslandGlance"));
    for field in ["pub page", "pub units", "pub has_city", "pub weather"] {
        assert!(module.contains(field), "IslandGlance needs `{field}`");
    }
    for field in [
        "city_name",
        "temp_c",
        "weather_code",
        "is_day",
        "fetched_at_ms",
    ] {
        assert!(module.contains(field), "the glance weather needs `{field}`");
    }
}

#[test]
fn sources_snapshot_the_glance_and_demand_drives_the_refresher() {
    let sources = read("src/state_feed/sources.rs");
    assert!(
        sources.contains("StateTopic::IslandGlance"),
        "sources.rs must serve the IslandGlance topic"
    );
    assert!(
        sources.contains("island_glance::"),
        "sources.rs delegates to the island_glance module"
    );
    let demand = fn_body(&sources, "pub(super) fn demand_changed(");
    assert!(
        demand.contains("StateTopic::IslandGlance"),
        "the first subscriber starts and the last unsubscribe stops the refresher"
    );
}

#[test]
fn the_refresher_has_a_fifteen_minute_cadence_and_reuses_the_weather_fetch_path() {
    let module = read("src/island_glance.rs");
    assert!(
        module.contains("15 * 60")
            || module.contains("900_000")
            || module.contains("900000")
            || module.contains("15 * 60 * 1000"),
        "a 15 minute refresh cadence"
    );
    assert!(
        module.contains("weather::"),
        "current conditions come from the existing src/weather.rs forecast path"
    );
}

#[test]
fn nothing_is_logged_or_persisted() {
    let module = code_only(&read("src/island_glance.rs"));
    let policy = code_only(&read("src/island_glance/policy.rs"));
    for source in [&module, &policy] {
        for banned in [
            "println!",
            "eprintln!",
            "tracing::",
            "log::",
            "dbg!",
            "std::fs",
            "File::create",
            "OpenOptions",
            "fs::write",
        ] {
            assert!(!source.contains(banned), "must not contain {banned}");
        }
    }
}

#[test]
fn the_page_and_units_mirror_the_weather_section_and_the_refresher_stops_on_exit() {
    let module = read("src/island_glance.rs");
    assert!(
        module.contains("last_tab") && module.contains("units"),
        "page and units mirror the weather section"
    );
    assert!(
        module.contains("notify") || read("src/state_feed/sources.rs").contains("island_glance::"),
        "a weather-section change re-notifies the glance topic"
    );
    let exit = read("src/main.rs");
    assert!(
        exit.contains("island_glance::stop") || exit.contains("island_glance::shutdown"),
        "the refresher stops on graceful exit (island_glance::stop / ::shutdown called from main.rs)"
    );
}
