//! PRD-34 `system-status` feed topic wiring contract (RED until the topic ships).
//!
//! The hub and sources are crate-private in a binary crate, so this pins the wiring from source text, the same way the
//! repo's other contract tests do. Behaviour of the pure mappers is in `system_status_mapping.rs`; per-window ACL and
//! the inventory are in `state_feed_acl.rs`.
//!
//! "A topic with no subscriber has no thread and no timer" holds by construction when (a) the topic has a hub
//! `poll_interval` (the hub's per-topic dispatcher only runs while subscribed), (b) `poll`/`demand_changed` handle it
//! and (c) the status module spawns nothing of its own. (c) is asserted below.
use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative))
        .unwrap_or_else(|_| panic!("{relative} must exist"))
        .replace("\r\n", "\n")
}

/// Text of `fn <name>` from its signature to the matching closing brace.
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

fn strip_line_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_state_topic_enum_and_inventory_include_system_status() {
    let state = read("src/state_feed/mod.rs");
    assert!(
        state.contains("SystemStatus,"),
        "StateTopic needs a SystemStatus variant"
    );
    let all_start = state
        .find("pub const ALL: [StateTopic;")
        .expect("StateTopic::ALL");
    let all_end = all_start + state[all_start..].find("];").expect("end of ALL");
    assert!(
        state[all_start..all_end].contains("StateTopic::SystemStatus"),
        "StateTopic::ALL must list SystemStatus"
    );
    let name = fn_body(&state, "pub const fn name(self)");
    assert!(
        name.contains("StateTopic::SystemStatus => \"system-status\""),
        "wire name must be kebab-case `system-status`"
    );
    let topics = read("src/state_feed/topics.rs");
    assert!(
        topics.contains("(\"system-status\", &[\"island-panel\", \"top-bar\"])"),
        "inventory entry must authorise exactly the top bar and the island panel"
    );
}

#[test]
fn the_frame_cap_is_8_kib() {
    let state = read("src/state_feed/mod.rs");
    let body = fn_body(&state, "const fn max_frame_bytes(self)");
    let at = body
        .find("StateTopic::SystemStatus")
        .expect("max_frame_bytes must cover SystemStatus");
    let arrow = at + body[at..].find("=>").expect("match arm");
    let value = body[arrow + 2..]
        .split(',')
        .next()
        .unwrap_or_default()
        .trim();
    assert_eq!(value, "8 * 1024");
}

#[test]
fn the_topic_polls_every_two_seconds_and_only_through_the_hub() {
    let sources = read("src/state_feed/sources.rs");
    let interval = fn_body(&sources, "pub(super) fn poll_interval(topic: StateTopic)");
    assert!(
        interval.contains("StateTopic::SystemStatus"),
        "poll_interval must schedule the topic (hub polls only while subscribed)"
    );
    assert!(
        interval.contains("from_secs(2)") || interval.contains("STATUS_POLL"),
        "2 s cadence"
    );
    if interval.contains("STATUS_POLL") {
        let constant = sources
            .lines()
            .find(|line| line.contains("const STATUS_POLL"))
            .expect("STATUS_POLL constant");
        assert!(constant.contains("from_secs(2)"), "{constant}");
    }
    let poll = fn_body(&sources, "pub(super) fn poll(topic: StateTopic)");
    assert!(
        poll.contains("StateTopic::SystemStatus"),
        "poll must report change only (round_and_diff)"
    );
    assert!(
        poll.contains("round_and_diff") || poll.contains("system_status::"),
        "poll must delegate to the system_status module's diff"
    );
    // Tolerant of added parameters (the signature gained an `AppHandle`): match the name, keep the arm check.
    let demand = fn_body(&sources, "fn demand_changed(");
    assert!(
        demand.contains("StateTopic::SystemStatus"),
        "demand_changed must reset the diff baseline and CPU sampler when the last subscriber leaves"
    );
    let snapshot = &sources[..sources.find("pub(super) fn poll_interval").unwrap()];
    assert!(
        snapshot.contains("StateTopic::SystemStatus") && snapshot.contains("system_status::"),
        "the snapshot arm must read crate::system_status"
    );
}

#[test]
fn the_payload_type_reaches_the_generated_bindings_and_the_renderer_payload_map() {
    let main = read("src/main.rs");
    assert!(
        main.contains("mod system_status;"),
        "main.rs declares the module"
    );
    let bindings = read("src/ipc/bindings.rs");
    assert!(
        bindings.contains(".typ::<crate::system_status::SystemStatus>()"),
        "register the payload so the TS type is generated"
    );
    let generated = read("../src/ipc/bindings.ts");
    assert!(
        generated.contains("export type SystemStatus"),
        "run `npm run bindings:generate`"
    );
    let map = read("../src/lib/stateFeedTopics.ts");
    assert!(
        map.contains("'system-status': SystemStatus"),
        "StateTopicPayloads needs the system-status payload"
    );
}

#[test]
fn the_module_spawns_no_thread_or_timer_of_its_own() {
    for file in ["src/system_status.rs", "src/system_status/mapping.rs"] {
        let source = strip_line_comments(&read(file));
        for forbidden in [
            "thread::spawn",
            "std::thread",
            "tokio::spawn",
            "spawn_blocking",
            "tokio::time",
            "Timer",
            "interval(",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} must not use `{forbidden}`: the hub's subscriber-gated poll is the only timer"
            );
        }
    }
}

#[test]
fn mapping_is_pure_std_and_serde() {
    let source = strip_line_comments(&read("src/system_status/mapping.rs"));
    for forbidden in ["crate::", "windows::", "tauri", "unsafe"] {
        assert!(
            !source.contains(forbidden),
            "mapping.rs must stay Win32-free and crate-independent (found `{forbidden}`)"
        );
    }
}

#[test]
fn the_process_manager_guard_admits_the_top_bar() {
    let source = read("src/process_manager.rs");
    let body = fn_body(&source, "pub async fn show_process_manager(");
    assert!(
        body.contains("TOP_BAR") || body.contains("\"top-bar\""),
        "the Rust label guard must accept the top bar, not only BOTTOM_BAR_LABEL (commands.json alone is not enough)"
    );
    assert!(
        body.contains("same_registered_instance"),
        "the exact-registered-instance check must stay"
    );
}

#[test]
fn the_generated_top_bar_capability_grants_show_process_manager() {
    let capability = read("capabilities/generated/top-bar.json");
    assert!(
        capability.contains("allow-show-process-manager"),
        "rebuild so build.rs regenerates capabilities/generated/top-bar.json"
    );
}
