//! Quick Commands declared inputs: the Rust-owned remembered-values store.
//! File `jasonshell-quick-command-inputs-v1.json` (`.dev.json` in debug builds). Pure file I/O in a scratch dir.
//!
//! Wired in `quick_commands.rs` as `#[cfg(test)] mod memory_tests;`.

use super::memory::{
    memory_file_name, MemoryStore, RememberedValue, MAX_COMMANDS, MAX_FILE_BYTES,
    MAX_VALUES_PER_COMMAND,
};
use crate::settings::{
    QuickCommandEntry, QuickCommandInput, QuickCommandMode, QuickCommandsSettings,
};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-input-memory-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join(memory_file_name())
    }
    fn names(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(name: &str, max_length: Option<u32>) -> QuickCommandInput {
    QuickCommandInput::Text {
        name: name.into(),
        label: name.to_uppercase(),
        required: false,
        max_length,
        default: None,
    }
}

fn secret(name: &str) -> QuickCommandInput {
    QuickCommandInput::Secret {
        name: name.into(),
        label: name.to_uppercase(),
        required: false,
        max_length: None,
        env: None,
    }
}

fn entry(id: &str, inputs: Vec<QuickCommandInput>) -> QuickCommandEntry {
    QuickCommandEntry {
        id: id.into(),
        label: id.into(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: Vec::new(),
        commands: vec!["echo hi".into()],
        cwd: None,
        artifact_location: None,
        inputs,
    }
}

fn resolved(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn settings_with(entries: Vec<QuickCommandEntry>) -> QuickCommandsSettings {
    let mut settings = crate::settings::ShellSettings::default().quick_commands;
    settings.entries = entries;
    settings
}

fn stored(store: &MemoryStore, id: &str) -> Vec<(String, String)> {
    let mut values: Vec<(String, String)> = store
        .values_for(id)
        .into_iter()
        .map(|RememberedValue { name, value }| (name, value))
        .collect();
    values.sort();
    values
}

#[test]
fn file_name_follows_the_build_profile() {
    let name = memory_file_name();
    if cfg!(debug_assertions) {
        assert_eq!(name, "jasonshell-quick-command-inputs-v1.dev.json");
    } else {
        assert_eq!(name, "jasonshell-quick-command-inputs-v1.json");
    }
}

#[test]
fn only_declared_text_values_are_remembered_and_secrets_never_reach_the_file() {
    let scratch = Scratch::new("secrets");
    let entry = entry("release", vec![text("tag", None), secret("token")]);
    let mut store = MemoryStore::default();
    store.remember(
        &entry,
        &resolved(&[
            ("tag", "v1.2.0"),
            ("token", "ghp_NeverOnDisk-123"),
            ("ghost", "undeclared"),
        ]),
        10,
    );
    assert_eq!(
        stored(&store, "release"),
        vec![("tag".to_string(), "v1.2.0".to_string())]
    );
    store.save(&scratch.file()).unwrap();

    let raw = fs::read_to_string(scratch.file()).unwrap();
    assert!(!raw.contains("ghp_NeverOnDisk-123"), "{raw}");
    assert!(!raw.contains("undeclared"), "{raw}");
    assert!(
        !raw.contains("token"),
        "the secret's name is not stored either: {raw}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["version"], 1);
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["id"], "release");
    assert_eq!(
        commands[0]["values"],
        json!([{"name": "tag", "value": "v1.2.0"}])
    );
    assert_eq!(commands[0]["updatedAtEpochMs"], 10);
}

#[test]
fn values_round_trip_through_the_file_and_overwrite_per_command() {
    let scratch = Scratch::new("roundtrip");
    let entry = entry("release", vec![text("tag", None), text("note", None)]);
    let mut store = MemoryStore::default();
    store.remember(&entry, &resolved(&[("tag", "v1"), ("note", "first")]), 1);
    store.remember(&entry, &resolved(&[("tag", "v2")]), 2);
    store.save(&scratch.file()).unwrap();

    let loaded = MemoryStore::load(&scratch.file()).unwrap();
    assert_eq!(
        stored(&loaded, "release"),
        vec![("tag".to_string(), "v2".to_string())]
    );
    let map = loaded.values_map("release");
    assert_eq!(map.get("tag").map(String::as_str), Some("v2"));
    assert!(
        !map.contains_key("note"),
        "a new run replaces the command's remembered set"
    );
    assert!(loaded.values_for("other").is_empty());
}

#[test]
fn a_missing_file_loads_as_an_empty_store() {
    let scratch = Scratch::new("missing");
    let store = MemoryStore::load(&scratch.file()).unwrap();
    assert_eq!(store.command_count(), 0);
}

#[test]
fn the_store_keeps_at_most_256_commands_dropping_the_least_recently_used() {
    assert_eq!(MAX_COMMANDS, 256);
    let mut store = MemoryStore::default();
    for index in 0..257u64 {
        let id = format!("cmd-{index}");
        store.remember(
            &entry(&id, vec![text("tag", None)]),
            &resolved(&[("tag", "v")]),
            index + 1,
        );
    }
    assert_eq!(store.command_count(), 256);
    assert!(store.values_for("cmd-0").is_empty(), "oldest dropped first");
    assert!(!store.values_for("cmd-256").is_empty());

    // Using a command again refreshes it, so the next eviction takes another one.
    store.remember(
        &entry("cmd-1", vec![text("tag", None)]),
        &resolved(&[("tag", "again")]),
        1_000,
    );
    store.remember(
        &entry("cmd-new", vec![text("tag", None)]),
        &resolved(&[("tag", "v")]),
        1_001,
    );
    assert_eq!(store.command_count(), 256);
    assert!(!store.values_for("cmd-1").is_empty());
    assert!(store.values_for("cmd-2").is_empty());
}

#[test]
fn a_hand_edited_file_with_too_many_values_never_yields_more_than_sixteen() {
    assert_eq!(MAX_VALUES_PER_COMMAND, 16);
    let scratch = Scratch::new("values-cap");
    let values: Vec<_> = (0..20)
        .map(|i| json!({"name": format!("v{i}"), "value": "x"}))
        .collect();
    let file = json!({"version": 1, "commands": [{"id": "wide", "values": values, "updatedAtEpochMs": 1}]});
    fs::write(scratch.file(), file.to_string()).unwrap();
    let store = MemoryStore::load(&scratch.file()).unwrap();
    assert!(store.values_for("wide").len() <= 16);
}

#[test]
fn the_saved_file_never_exceeds_256_kib_and_keeps_the_most_recent_commands() {
    assert_eq!(MAX_FILE_BYTES, 256 * 1024);
    let scratch = Scratch::new("size-cap");
    let inputs: Vec<_> = (0..16)
        .map(|i| text(&format!("a{i}"), Some(4096)))
        .collect();
    let big: Vec<(String, String)> = (0..16)
        .map(|i| (format!("a{i}"), "x".repeat(4096)))
        .collect();
    let pairs: HashMap<String, String> = big.into_iter().collect();
    let mut store = MemoryStore::default();
    for index in 0..20u64 {
        store.remember(
            &entry(&format!("big-{index}"), inputs.clone()),
            &pairs,
            index + 1,
        );
    }
    store.save(&scratch.file()).unwrap();
    let size = fs::metadata(scratch.file()).unwrap().len() as usize;
    assert!(size <= 256 * 1024, "file is {size} bytes");
    let reloaded = MemoryStore::load(&scratch.file()).unwrap();
    assert!(
        !reloaded.values_for("big-19").is_empty(),
        "most recent kept"
    );
    assert!(
        reloaded.values_for("big-0").is_empty(),
        "least recent dropped to fit"
    );
}

#[test]
fn a_corrupt_file_is_backed_up_and_the_store_starts_empty() {
    let scratch = Scratch::new("corrupt");
    fs::write(scratch.file(), b"{ definitely not json").unwrap();
    let mut store = MemoryStore::load(&scratch.file()).unwrap();
    assert_eq!(store.command_count(), 0);
    assert!(!scratch.file().exists(), "the corrupt file is moved aside");
    assert!(
        scratch.names().iter().any(|name| name.contains("corrupt")),
        "a backup remains: {:?}",
        scratch.names()
    );
    store.remember(
        &entry("release", vec![text("tag", None)]),
        &resolved(&[("tag", "v1")]),
        5,
    );
    store.save(&scratch.file()).unwrap();
    assert_eq!(
        stored(&MemoryStore::load(&scratch.file()).unwrap(), "release").len(),
        1
    );
}

#[test]
fn an_oversized_file_is_backed_up_and_the_store_starts_empty() {
    let scratch = Scratch::new("oversize");
    let file = json!({"version": 1, "commands": [{
        "id": "big", "values": [{"name": "a", "value": "x".repeat(300_000)}], "updatedAtEpochMs": 1
    }]});
    fs::write(scratch.file(), file.to_string()).unwrap();
    let store = MemoryStore::load(&scratch.file()).unwrap();
    assert_eq!(store.command_count(), 0);
    assert!(
        scratch.names().iter().any(|name| name.contains("corrupt")),
        "{:?}",
        scratch.names()
    );
}

#[test]
fn saving_settings_prunes_deleted_commands_removed_inputs_and_inputs_that_became_secret() {
    let mut store = MemoryStore::default();
    let before = |id: &str, inputs: Vec<QuickCommandInput>| entry(id, inputs);
    store.remember(
        &before(
            "keep",
            vec![text("tag", None), text("note", None), text("old", None)],
        ),
        &resolved(&[("tag", "v1"), ("note", "n"), ("old", "o")]),
        1,
    );
    store.remember(
        &before("flipped", vec![text("token", None)]),
        &resolved(&[("token", "was-text")]),
        2,
    );
    store.remember(
        &before("gone", vec![text("x", None)]),
        &resolved(&[("x", "1")]),
        3,
    );
    assert_eq!(store.command_count(), 3);

    let settings = settings_with(vec![
        entry("keep", vec![text("tag", None), text("note", None)]),
        entry("flipped", vec![secret("token")]),
    ]);
    store.prune(&settings);

    assert_eq!(
        stored(&store, "keep"),
        vec![
            ("note".to_string(), "n".to_string()),
            ("tag".to_string(), "v1".to_string())
        ]
    );
    assert!(
        store.values_for("flipped").is_empty(),
        "an input that became secret loses its stored value"
    );
    assert!(store.values_for("gone").is_empty());
    assert_eq!(
        store.command_count(),
        1,
        "commands left with no values are dropped"
    );
}

#[test]
fn remembered_value_serializes_as_a_name_value_pair_for_the_panel() {
    let value = RememberedValue {
        name: "tag".into(),
        value: "v1".into(),
    };
    assert_eq!(
        serde_json::to_value(&value).unwrap(),
        json!({"name": "tag", "value": "v1"})
    );
}

#[test]
fn the_read_path_returns_only_values_for_the_commands_current_text_inputs() {
    let mut store = MemoryStore::default();
    let old = entry(
        "release",
        vec![
            text("tag", None),
            text("note", None),
            text("old", None),
            text("token", None),
        ],
    );
    store.remember(
        &old,
        &resolved(&[
            ("tag", "v1"),
            ("note", "n"),
            ("old", "gone"),
            ("token", "was-text"),
        ]),
        1,
    );
    // `old` was removed and `token` is a Secret now; the file has not been pruned yet.
    let current = entry(
        "release",
        vec![text("note", None), text("tag", None), secret("token")],
    );
    let read: Vec<(String, String)> = store
        .values_for_entry(&current)
        .into_iter()
        .map(|RememberedValue { name, value }| (name, value))
        .collect();
    assert_eq!(
        read,
        vec![
            ("note".to_string(), "n".to_string()),
            ("tag".to_string(), "v1".to_string())
        ],
        "declaration order, current Text inputs only"
    );
    assert!(store
        .values_for_entry(&entry("other", vec![text("tag", None)]))
        .is_empty());
}

#[test]
fn values_that_look_secret_are_never_remembered() {
    let mut store = MemoryStore::default();
    let entry = entry(
        "release",
        vec![
            text("a", None),
            text("b", None),
            text("c", None),
            text("d", None),
            text("ok", None),
        ],
    );
    store.remember(
        &entry,
        &resolved(&[
            ("a", "ghp_abcdef123456"),
            ("b", "sk-live-abc"),
            ("c", "--token=abc"),
            ("d", "Bearer abc.def"),
            ("ok", "v1.2.0"),
        ]),
        1,
    );
    assert_eq!(
        stored(&store, "release"),
        vec![("ok".to_string(), "v1.2.0".to_string())]
    );
}

#[test]
fn only_the_newest_corrupt_backup_is_kept() {
    let scratch = Scratch::new("backups");
    for stamp in [100, 200, 300] {
        let old = scratch
            .file()
            .with_extension(format!("corrupt-{stamp}.bak"));
        fs::write(&old, format!("old backup {stamp}")).unwrap();
    }
    fs::write(scratch.file(), b"{ not json").unwrap();
    let store = MemoryStore::load(&scratch.file()).unwrap();
    assert_eq!(store.command_count(), 0);
    let backups: Vec<String> = scratch
        .names()
        .into_iter()
        .filter(|name| name.contains(".corrupt-") && name.ends_with(".bak"))
        .collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    let kept = fs::read_to_string(scratch.0.join(&backups[0])).unwrap();
    assert_eq!(kept, "{ not json", "the newest backup is the one just made");
}

fn text_with_default(name: &str, max_length: Option<u32>, default: &str) -> QuickCommandInput {
    QuickCommandInput::Text {
        name: name.into(),
        label: name.to_uppercase(),
        required: false,
        max_length,
        default: Some(default.into()),
    }
}

#[test]
fn the_read_path_drops_values_longer_than_the_inputs_current_max_length() {
    let mut store = MemoryStore::default();
    let before = entry(
        "release",
        vec![text("tag", Some(4096)), text("note", Some(4096))],
    );
    store.remember(
        &before,
        &resolved(&[("tag", &"x".repeat(200)), ("note", "short")]),
        1,
    );
    let now = entry(
        "release",
        vec![text("tag", Some(50)), text("note", Some(50))],
    );
    let read: Vec<(String, String)> = store
        .values_for_entry(&now)
        .into_iter()
        .map(|RememberedValue { name, value }| (name, value))
        .collect();
    assert_eq!(read, vec![("note".to_string(), "short".to_string())]);
    // The default maximum (1024) applies when the input declares none.
    let unbounded = entry("release", vec![text("tag", None), text("note", None)]);
    assert_eq!(store.values_for_entry(&unbounded).len(), 2);
}

#[test]
fn the_read_path_drops_values_with_control_characters_or_a_secret_look() {
    let mut store = MemoryStore::default();
    let entry = entry("release", vec![text("tag", None)]);
    store.remember(&entry, &resolved(&[("tag", "v1")]), 1);
    let file = {
        let scratch = Scratch::new("hand-edit");
        store.save(&scratch.file()).unwrap();
        let raw = fs::read_to_string(scratch.file()).unwrap();
        // A hand edit that bypasses `remember`.
        fs::write(scratch.file(), raw.replace("v1", "a\\u001bb")).unwrap();
        MemoryStore::load(&scratch.file()).unwrap()
    };
    assert!(file.values_for_entry(&entry).is_empty());
    let ghp = {
        let scratch = Scratch::new("hand-edit-secret");
        store.save(&scratch.file()).unwrap();
        let raw = fs::read_to_string(scratch.file()).unwrap();
        fs::write(scratch.file(), raw.replace("v1", "ghp_abcdef123456")).unwrap();
        MemoryStore::load(&scratch.file()).unwrap()
    };
    assert!(ghp.values_for_entry(&entry).is_empty());
}

#[test]
fn pruning_on_settings_save_removes_values_longer_than_the_current_max_length() {
    let mut store = MemoryStore::default();
    store.remember(
        &entry(
            "release",
            vec![text("tag", Some(4096)), text("note", Some(4096))],
        ),
        &resolved(&[("tag", &"x".repeat(200)), ("note", "short")]),
        1,
    );
    store.prune(&settings_with(vec![entry(
        "release",
        vec![text("tag", Some(50)), text("note", Some(50))],
    )]));
    assert_eq!(
        stored(&store, "release"),
        vec![("note".to_string(), "short".to_string())]
    );
    store.prune(&settings_with(vec![entry(
        "release",
        vec![text("tag", Some(50)), text("note", Some(3))],
    )]));
    assert_eq!(store.command_count(), 0, "nothing left to remember");
}

#[test]
fn a_value_equal_to_the_inputs_default_is_not_remembered_so_a_changed_default_takes_effect() {
    let mut store = MemoryStore::default();
    let v1 = entry("release", vec![text_with_default("tag", None, "v1")]);
    store.remember(&v1, &resolved(&[("tag", "v1")]), 1);
    assert!(
        store.values_for("release").is_empty(),
        "the default itself is not a remembered choice"
    );

    // The default changes to v2: the next run resolves to v2, not to a stale remembered v1.
    let v2 = entry("release", vec![text_with_default("tag", None, "v2")]);
    let remembered = store.values_map("release");
    let resolved_now = super::inputs::resolve_inputs(&v2, &[], &remembered).expect("resolves");
    assert_eq!(resolved_now.get("tag").map(|v| v.as_str()), Some("v2"));
    let as_plain: HashMap<String, String> = resolved_now
        .iter()
        .map(|(name, value)| (name.clone(), value.as_str().to_string()))
        .collect();
    store.remember(&v2, &as_plain, 2);
    assert!(store.values_for("release").is_empty());

    // A value the user typed that differs from the default is still remembered and still wins.
    store.remember(&v2, &resolved(&[("tag", "custom")]), 3);
    assert_eq!(
        stored(&store, "release"),
        vec![("tag".to_string(), "custom".to_string())]
    );
    let again = super::inputs::resolve_inputs(&v2, &[], &store.values_map("release")).unwrap();
    assert_eq!(again.get("tag").map(|v| v.as_str()), Some("custom"));
}
