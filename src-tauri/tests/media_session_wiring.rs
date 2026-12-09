//! PRD-33 media now-playing: wiring contract (source-text level, no Win32). RED until the `media` topic,
//! `media_control` command and `media_session.rs` exist. Whitespace-insensitive where a formatter may reflow.
use serde::Deserialize;
use std::{fs, path::PathBuf};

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

/// Text from `signature` to the first line that is exactly a closing brace at `indent` (or the end).
fn block(source: &str, signature: &str, indent: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let rest = &source[start..];
    let end = rest.find(&format!("\n{indent}}}\n")).unwrap_or(rest.len());
    rest[..end].to_string()
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
}

#[test]
fn media_topic_is_named_media_and_in_the_enum_and_all() {
    let src = read("src/state_feed/mod.rs");
    assert!(
        compact(&src).contains("StateTopic::Media=>\"media\""),
        "name() arm"
    );
    assert!(block(&src, "pub const ALL", "    ").contains("StateTopic::Media"));
    assert!(block(&src, "pub enum StateTopic", "").contains("Media"));
}

#[test]
fn media_topic_frame_cap_is_16_kib() {
    let src = read("src/state_feed/mod.rs");
    let body = block(&src, "fn max_frame_bytes", "    ");
    let at = body.find("StateTopic::Media").expect("Media has a cap arm");
    let after = &body[at..];
    let arrow = after.find("=>").expect("arm arrow");
    let value = after[arrow + 2..].split(',').next().unwrap().trim();
    assert_eq!(value, "16 * 1024");
}

#[test]
fn media_topic_is_in_the_inventory_for_the_top_bar_and_island_panel() {
    let src = compact(&read("src/state_feed/topics.rs"));
    assert!(
        src.contains("(\"media\",&[\"island-panel\",\"top-bar\"])"),
        "inventory row"
    );
}

#[test]
fn media_topic_has_a_snapshot_arm_and_a_demand_hook_but_no_poll() {
    let src = read("src/state_feed/sources.rs");
    assert!(src.contains("StateTopic::Media"), "snapshot arm");
    assert!(
        compact(&src).contains("media_session::"),
        "sources.rs delegates the snapshot and demand to media_session"
    );
    let demand = block(&src, "fn demand_changed", "");
    assert!(
        demand.contains("StateTopic::Media"),
        "demand_changed starts/stops the media worker"
    );
    let poll_interval = block(&src, "fn poll_interval", "");
    assert!(
        !poll_interval.contains("StateTopic::Media"),
        "media is event driven: no poll_interval arm"
    );
    let poll = block(&src, "pub(super) fn poll(", "");
    assert!(!poll.contains("StateTopic::Media"), "media has no poll arm");
}

#[test]
fn media_session_glue_never_sleeps_persists_or_logs_titles() {
    let src = read("src/media_session.rs");
    for banned in [
        "thread::sleep",
        "sleep(",
        "std::fs",
        "File::create",
        "OpenOptions",
        "TryGetThumbnailAsync",
        "Thumbnail",
        "interval(",
    ] {
        assert!(
            !src.contains(banned),
            "media_session.rs must not contain `{banned}`"
        );
    }
    // Titles are user data: no logging macro statement may mention them.
    let lines: Vec<&str> = src.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let logs = [
            "tracing::",
            "info!(",
            "debug!(",
            "warn!(",
            "error!(",
            "trace!(",
            "println!(",
            "eprintln!(",
        ]
        .iter()
        .any(|m| line.contains(m));
        if !logs {
            continue;
        }
        let window = lines[i..lines.len().min(i + 5)].join(" ").to_lowercase();
        let statement = window.split(';').next().unwrap_or("");
        for word in ["title", "artist", "album"] {
            assert!(
                !statement.contains(word),
                "logging mentions `{word}` near line {}",
                i + 1
            );
        }
    }
    for needed in [
        "SessionsChanged",
        "CurrentSessionChanged",
        "MediaPropertiesChanged",
        "PlaybackInfoChanged",
    ] {
        assert!(src.contains(needed), "must subscribe to {needed}");
    }
    assert!(
        src.contains("mod model"),
        "pure model lives in media_session/model.rs"
    );
}

#[test]
fn media_control_is_a_top_bar_and_island_panel_async_command() {
    let commands: Vec<Entry> =
        serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses");
    let entry = commands
        .iter()
        .find(|e| e.name == "media_control")
        .expect("media_control is registered");
    assert_eq!(
        entry.windows,
        vec!["island-panel".to_string(), "top-bar".to_string()]
    );
    assert_eq!(entry.thread.as_deref(), Some("async"));
    assert_eq!(entry.path, "media_session::media_control");
    let names: Vec<&str> = commands.iter().map(|e| e.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "commands.json stays sorted");
}

#[test]
fn media_control_authorizes_first_and_the_action_is_validated_by_serde() {
    let src = read("src/media_session.rs");
    let at = src.find("fn media_control").expect("handler");
    assert!(src[..at].contains("#[tauri::command]") && src[..at].contains("specta::specta"));
    let body = &src[at..];
    let end = body.find("\n}\n").unwrap_or(body.len());
    assert!(
        body[..end].contains("authorize"),
        "calls crate::ipc::policy::authorize"
    );
    let c = compact(&src);
    for action in ["PlayPause", "Next", "Previous"] {
        assert!(c.contains(action), "action {action}");
    }
    assert!(
        c.contains("rename_all=\"camelCase\""),
        "action wire names are camelCase"
    );
}

#[test]
fn seek_volume_and_mute_authorize_first_refuse_after_exit_and_validate_input() {
    let src = read("src/media_session.rs");
    for name in ["media_seek", "media_set_volume", "media_set_mute"] {
        let at = src
            .find(&format!("pub async fn {name}"))
            .unwrap_or_else(|| panic!("{name} handler"));
        assert!(
            src[..at].ends_with("#[tauri::command]\n#[specta::specta]\n"),
            "{name} is a specta command"
        );
        let body = &src[at..];
        let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
        let auth = body.find("authorize(&window, \"").expect("authorizes");
        let exit = body.find("while_running").expect("refused after exit");
        assert!(auth < exit, "{name}: authorize before the exit check");
        assert!(body.contains(&format!("authorize(&window, \"{name}\")")));
    }
    let c = compact(&src);
    assert!(
        c.contains("percent_to_scalar(percent)"),
        "volume is validated"
    );
    assert!(c.contains("position_ms.is_finite()"), "seek is validated");
    assert!(c.contains("VOLUME_LATEST.claim"), "volume is latest-wins");
}

#[test]
fn media_payload_types_are_exported_to_the_bindings() {
    let src = compact(&read("src/ipc/bindings.rs"));
    assert!(
        src.contains(".typ::<crate::media_session::MediaSnapshot>()"),
        "MediaSnapshot typ"
    );
}

#[test]
fn renderer_payload_map_lists_the_media_topic() {
    let src = fs::read_to_string(root().join("../src/lib/stateFeedTopics.ts"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        compact(&src).contains("media:MediaSnapshot"),
        "StateTopicPayloads has `media: MediaSnapshot`"
    );
}
