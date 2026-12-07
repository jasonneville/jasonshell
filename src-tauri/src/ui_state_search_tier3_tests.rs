//! Tier 3 item 3 (R5) RED tests: the `searchUsage` and `searchPanel` UI-state sections.
//!
//! UNWIRED on purpose. Wire inside `ui_state.rs` (it needs the module's private items):
//!   `#[cfg(test)] #[path = "ui_state_search_tier3_tests.rs"] mod search_tier3_tests;`
//! Required additions: `UiStateSectionName::{SearchUsage, SearchPanel}` (camelCase on the wire), `Document`,
//! `UiStateSnapshot` (`search_usage`, `search_panel`) and `MigrateUiStateRequest` fields, and the constants
//! `MAX_SEARCH_USAGE_ENTRIES` (1000), `MAX_SEARCH_USAGE_KEY_CHARS` (256), `MAX_SEARCH_USAGE_COUNT` (1_000_000),
//! `MAX_SEARCH_USAGE_BYTES` (256 KiB). Rejection, never clamping: the renderer clamps before saving.

use super::*;
use serde_json::json;
use std::sync::Arc;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-ui-state-search-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join(UI_STATE_FILE)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(name: UiStateSectionName, expected: u32, value: Value) -> SaveUiStateRequest {
    SaveUiStateRequest {
        section: name,
        expected_revision: expected,
        value,
    }
}

fn usage(counts: Value) -> Value {
    json!({ "version": 1, "counts": counts })
}

fn panel(width: i64, height: i64) -> Value {
    json!({ "version": 1, "width": width, "height": height })
}

fn rejected(name: UiStateSectionName, value: Value) -> IpcError {
    let dir = TempDir::new("rejected");
    let store = UiStateStore::new(dir.file());
    let error = store
        .save(save(name, 0, value))
        .expect_err("value must be rejected");
    assert_eq!(
        store.snapshot().unwrap().revision,
        0,
        "a rejected save changes nothing"
    );
    assert!(!dir.file().exists(), "a rejected save writes no file");
    error
}

// ---- wire -------------------------------------------------------------------------------------

#[test]
fn section_names_are_camel_case_on_the_wire() {
    assert_eq!(
        serde_json::to_value(UiStateSectionName::SearchUsage).unwrap(),
        "searchUsage"
    );
    assert_eq!(
        serde_json::to_value(UiStateSectionName::SearchPanel).unwrap(),
        "searchPanel"
    );
    let request: SaveUiStateRequest = serde_json::from_value(json!({
        "section": "searchPanel", "expectedRevision": 0, "value": panel(720, 560)
    }))
    .unwrap();
    assert_eq!(request.section, UiStateSectionName::SearchPanel);
}

#[test]
fn a_fresh_store_has_both_sections_absent() {
    let dir = TempDir::new("fresh");
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.search_usage.revision, 0);
    assert_eq!(snapshot.search_usage.value, None);
    assert_eq!(snapshot.search_panel.revision, 0);
    assert_eq!(snapshot.search_panel.value, None);
    assert!(snapshot.initial);
    let json = serde_json::to_value(&snapshot).unwrap();
    assert!(json.get("searchUsage").is_some() && json.get("searchPanel").is_some());
}

// ---- searchUsage validation -------------------------------------------------------------------

#[test]
fn a_valid_usage_book_saves_and_survives_restart() {
    let dir = TempDir::new("usage-ok");
    let value = usage(json!({ "app:code": 3, "folder:work": 1 }));
    {
        let store = UiStateStore::new(dir.file());
        let snapshot = store
            .save(save(UiStateSectionName::SearchUsage, 0, value.clone()))
            .unwrap();
        assert_eq!(snapshot.search_usage.revision, 1);
        assert_eq!(snapshot.search_usage.value, Some(value.clone()));
    }
    let reopened = UiStateStore::new(dir.file());
    assert_eq!(reopened.snapshot().unwrap().search_usage.value, Some(value));
}

#[test]
fn an_empty_counts_object_is_valid() {
    let dir = TempDir::new("usage-empty");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(UiStateSectionName::SearchUsage, 0, usage(json!({}))))
        .unwrap();
}

#[test]
fn usage_must_be_the_versioned_object_shape() {
    for value in [
        json!(null),
        json!([]),
        json!("x"),
        json!({}),
        json!({ "counts": {} }),
        json!({ "version": 2, "counts": {} }),
        json!({ "version": "1", "counts": {} }),
        json!({ "version": 1 }),
        json!({ "version": 1, "counts": [] }),
        json!({ "version": 1, "counts": { "a": 1 }, "extra": true }),
    ] {
        let error = rejected(UiStateSectionName::SearchUsage, value.clone());
        assert_eq!(error.code, IpcErrorCode::Invalid, "{value}");
    }
}

#[test]
fn usage_counts_must_be_positive_integers_within_the_cap() {
    assert_eq!(MAX_SEARCH_USAGE_COUNT, 1_000_000);
    for bad in [
        json!(0),
        json!(-1),
        json!(1.5),
        json!("3"),
        json!(null),
        json!(true),
        json!(MAX_SEARCH_USAGE_COUNT + 1),
        json!(u64::MAX),
    ] {
        rejected(
            UiStateSectionName::SearchUsage,
            usage(json!({ "app:code": bad.clone() })),
        );
    }
    let dir = TempDir::new("usage-edge");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ "a": 1, "b": MAX_SEARCH_USAGE_COUNT })),
        ))
        .unwrap();
}

#[test]
fn usage_entries_may_carry_a_last_used_day_and_legacy_numbers_still_save() {
    let dir = TempDir::new("usage-decay-shape");
    let store = UiStateStore::new(dir.file());
    let value = usage(json!({
        "legacy": 3,
        "decayed": { "n": 5, "d": 20_000 },
        "big": { "n": MAX_SEARCH_USAGE_COUNT, "d": 0 },
    }));
    let snapshot = store
        .save(save(UiStateSectionName::SearchUsage, 0, value.clone()))
        .expect("count-only and {n,d} entries are both valid");
    assert_eq!(snapshot.search_usage.value, Some(value));
}

#[test]
fn malformed_usage_entries_with_a_day_are_rejected() {
    for bad in [
        json!({ "n": 0, "d": 20_000 }),
        json!({ "n": MAX_SEARCH_USAGE_COUNT + 1, "d": 20_000 }),
        json!({ "n": 1 }),
        json!({ "d": 20_000 }),
        json!({ "n": "1", "d": 20_000 }),
        json!({ "n": 1, "d": -1 }),
        json!({ "n": 1, "d": 1.5 }),
        json!({ "n": 1, "d": 20_000, "extra": true }),
        json!([1, 20_000]),
    ] {
        rejected(
            UiStateSectionName::SearchUsage,
            usage(json!({ "app:code": bad.clone() })),
        );
    }
}

#[test]
fn a_full_usage_book_with_hashed_keys_and_max_values_fits_the_byte_cap() {
    let mut counts = serde_json::Map::new();
    for index in 0..MAX_SEARCH_USAGE_ENTRIES {
        counts.insert(
            format!("h1:{index:032x}"),
            json!({ "n": MAX_SEARCH_USAGE_COUNT, "d": u32::MAX }),
        );
    }
    let value = usage(Value::Object(counts));
    assert!(serialized_len(&value) < MAX_SEARCH_USAGE_BYTES);
    let dir = TempDir::new("usage-full");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(UiStateSectionName::SearchUsage, 0, value))
        .expect("1000 realistic entries validate");
}

#[test]
fn usage_keys_are_non_empty_and_bounded() {
    assert_eq!(MAX_SEARCH_USAGE_KEY_CHARS, 256);
    rejected(UiStateSectionName::SearchUsage, usage(json!({ "": 1 })));
    let too_long = "k".repeat(MAX_SEARCH_USAGE_KEY_CHARS + 1);
    rejected(
        UiStateSectionName::SearchUsage,
        usage(json!({ too_long: 1 })),
    );
    let dir = TempDir::new("usage-key");
    let store = UiStateStore::new(dir.file());
    let exact = "k".repeat(MAX_SEARCH_USAGE_KEY_CHARS);
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ exact: 1 })),
        ))
        .unwrap();
}

#[test]
fn usage_key_length_counts_chars_not_bytes() {
    let dir = TempDir::new("usage-chars");
    let store = UiStateStore::new(dir.file());
    let exact = "é".repeat(MAX_SEARCH_USAGE_KEY_CHARS);
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ exact: 1 })),
        ))
        .unwrap();
}

#[test]
fn usage_is_capped_at_1000_entries() {
    assert_eq!(MAX_SEARCH_USAGE_ENTRIES, 1000);
    let counts = |count: usize| {
        let mut map = serde_json::Map::new();
        for index in 0..count {
            map.insert(format!("k{index}"), json!(1));
        }
        usage(Value::Object(map))
    };
    rejected(UiStateSectionName::SearchUsage, counts(1001));
    let dir = TempDir::new("usage-cap");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(UiStateSectionName::SearchUsage, 0, counts(1000)))
        .unwrap();
}

#[test]
fn usage_is_capped_by_serialized_size() {
    assert_eq!(MAX_SEARCH_USAGE_BYTES, 256 * 1024);
    // 1000 keys of 256 chars is ~270 KiB: the entry cap alone would allow it, the byte cap must not.
    let mut map = serde_json::Map::new();
    for index in 0..1000 {
        map.insert(format!("{index:0>256}"), json!(1_000_000));
    }
    rejected(UiStateSectionName::SearchUsage, usage(Value::Object(map)));
}

// ---- searchPanel validation -------------------------------------------------------------------

#[test]
fn a_valid_panel_size_saves_at_the_inclusive_bounds() {
    for (width, height) in [(720, 560), (420, 320), (1200, 900), (420, 900), (1200, 320)] {
        let dir = TempDir::new("panel-ok");
        let store = UiStateStore::new(dir.file());
        let snapshot = store
            .save(save(
                UiStateSectionName::SearchPanel,
                0,
                panel(width, height),
            ))
            .unwrap();
        assert_eq!(
            snapshot.search_panel.value,
            Some(panel(width, height)),
            "{width}x{height}"
        );
    }
}

#[test]
fn panel_sizes_outside_the_bounds_are_rejected_not_clamped() {
    for (width, height) in [
        (419, 560),
        (1201, 560),
        (720, 319),
        (720, 901),
        (0, 0),
        (-720, 560),
        (i64::MAX, 560),
    ] {
        let error = rejected(UiStateSectionName::SearchPanel, panel(width, height));
        assert_eq!(error.code, IpcErrorCode::Invalid, "{width}x{height}");
    }
}

#[test]
fn panel_shape_is_strict() {
    for value in [
        json!(null),
        json!([720, 560]),
        json!({}),
        json!({ "version": 1, "width": 720 }),
        json!({ "version": 1, "height": 560 }),
        json!({ "version": 1, "width": "720", "height": 560 }),
        json!({ "version": 1, "width": 720.5, "height": 560 }),
        json!({ "version": 2, "width": 720, "height": 560 }),
        json!({ "width": 720, "height": 560 }),
        json!({ "version": 1, "width": 720, "height": 560, "x": 1 }),
    ] {
        rejected(UiStateSectionName::SearchPanel, value);
    }
}

// ---- CAS, revisions, independence -------------------------------------------------------------

#[test]
fn stale_expected_revisions_lose_for_both_new_sections() {
    let dir = TempDir::new("cas");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(720, 560)))
        .unwrap();
    let error = store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(800, 600)))
        .unwrap_err();
    assert_eq!(error.code, IpcErrorCode::Stale);
    assert_eq!(
        store.snapshot().unwrap().search_panel.value,
        Some(panel(720, 560))
    );
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ "a": 1 })),
        ))
        .unwrap();
    let error = store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ "a": 2 })),
        ))
        .unwrap_err();
    assert_eq!(error.code, IpcErrorCode::Stale);
}

#[test]
fn the_new_sections_do_not_conflict_with_each_other_or_with_the_old_ones() {
    let dir = TempDir::new("independent");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ "a": 1 })),
        ))
        .unwrap();
    store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(720, 560)))
        .unwrap();
    store
        .save(save(
            UiStateSectionName::ControlOrder,
            0,
            json!(["terminal"]),
        ))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.search_usage.revision, 1);
    assert_eq!(snapshot.search_panel.revision, 1);
    assert_eq!(snapshot.control_order.revision, 1);
    assert_eq!(snapshot.revision, 3, "one document revision per commit");
}

#[test]
fn concurrent_panel_writers_with_the_same_revision_have_one_winner() {
    let dir = TempDir::new("race");
    let store = Arc::new(UiStateStore::new(dir.file()));
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                store
                    .save(save(
                        UiStateSectionName::SearchPanel,
                        0,
                        panel(500 + index, 400),
                    ))
                    .is_ok()
            })
        })
        .collect();
    let winners = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .filter(|won| *won)
        .count();
    assert_eq!(winners, 1);
    assert_eq!(store.snapshot().unwrap().search_panel.revision, 1);
}

// ---- migration --------------------------------------------------------------------------------

#[test]
fn migration_seeds_absent_sections_once_first_writer_wins() {
    let dir = TempDir::new("migrate");
    let store = UiStateStore::new(dir.file());
    let first = MigrateUiStateRequest {
        search_usage: Some(usage(json!({ "app:code": 4 }))),
        search_panel: Some(panel(800, 600)),
        ..Default::default()
    };
    let (snapshot, changed, skipped) = store.migrate_if_absent(first.clone()).unwrap();
    assert!(changed && skipped.is_empty());
    assert_eq!(snapshot.revision, 1, "one document revision per migration");
    assert_eq!(snapshot.search_panel.value, Some(panel(800, 600)));

    let (again, changed, _) = store.migrate_if_absent(first).unwrap();
    assert!(!changed);
    assert_eq!(again, snapshot);

    let rival = MigrateUiStateRequest {
        search_panel: Some(panel(1000, 700)),
        search_usage: Some(usage(json!({ "other": 9 }))),
        ..Default::default()
    };
    let (after, changed, _) = store.migrate_if_absent(rival).unwrap();
    assert!(!changed);
    assert_eq!(after.search_panel.value, Some(panel(800, 600)));
    assert_eq!(
        after.search_usage.value,
        Some(usage(json!({ "app:code": 4 })))
    );
}

#[test]
fn migration_skips_an_invalid_new_section_by_label_and_still_commits_valid_ones() {
    let dir = TempDir::new("migrate-invalid");
    let store = UiStateStore::new(dir.file());
    let request = MigrateUiStateRequest {
        search_usage: Some(usage(json!({ "a": 0 }))),
        search_panel: Some(panel(720, 560)),
        control_order: Some(json!(["terminal"])),
        ..Default::default()
    };
    let (snapshot, changed, skipped) = store.migrate_if_absent(request).unwrap();
    assert!(changed);
    assert_eq!(skipped, vec!["search usage".to_string()]);
    assert_eq!(snapshot.search_usage.revision, 0, "can migrate later");
    assert_eq!(snapshot.search_panel.value, Some(panel(720, 560)));
    let (later, changed, skipped) = store
        .migrate_if_absent(MigrateUiStateRequest {
            search_usage: Some(usage(json!({ "a": 1 }))),
            ..Default::default()
        })
        .unwrap();
    assert!(changed && skipped.is_empty());
    assert_eq!(later.search_usage.value, Some(usage(json!({ "a": 1 }))));
}

#[test]
fn migration_with_only_invalid_new_sections_writes_nothing() {
    let dir = TempDir::new("migrate-none");
    let store = UiStateStore::new(dir.file());
    let (snapshot, changed, skipped) = store
        .migrate_if_absent(MigrateUiStateRequest {
            search_panel: Some(panel(100, 100)),
            search_usage: Some(json!("nope")),
            ..Default::default()
        })
        .unwrap();
    assert!(!changed && snapshot.initial && !dir.file().exists());
    assert_eq!(
        skipped,
        vec!["search usage".to_string(), "search panel".to_string()]
    );
}

// ---- rollback safety --------------------------------------------------------------------------

#[test]
fn a_document_written_before_these_sections_existed_loads_with_them_absent() {
    let dir = TempDir::new("old-document");
    fs::write(
        dir.file(),
        serde_json::to_vec(&json!({
            "version": 1, "revision": 4,
            "preferences": { "revision": 2, "value": { "fontId": "inter" } },
            "themes": { "revision": 0, "value": null },
            "launcherOrder": { "revision": 1, "value": ["a.lnk"] },
            "controlOrder": { "revision": 1, "value": ["terminal"] }
        }))
        .unwrap(),
    )
    .unwrap();
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert!(!snapshot.read_only && snapshot.error.is_none());
    assert_eq!(snapshot.revision, 4);
    assert_eq!(snapshot.search_usage.revision, 0);
    assert_eq!(snapshot.search_panel.value, None);
    assert_eq!(snapshot.launcher_order.value, Some(json!(["a.lnk"])));
    store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(720, 560)))
        .unwrap();
    assert_eq!(store.snapshot().unwrap().revision, 5);
}

#[test]
fn saving_the_new_sections_keeps_the_old_sections_byte_for_byte() {
    let dir = TempDir::new("keeps-old");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(
            UiStateSectionName::LauncherOrder,
            0,
            json!(["a.lnk", "b.lnk"]),
        ))
        .unwrap();
    store
        .save(save(
            UiStateSectionName::SearchUsage,
            0,
            usage(json!({ "a": 1 })),
        ))
        .unwrap();
    let reopened = UiStateStore::new(dir.file());
    assert_eq!(
        reopened.snapshot().unwrap().launcher_order.value,
        Some(json!(["a.lnk", "b.lnk"]))
    );
}

#[test]
fn an_older_build_that_does_not_know_the_new_sections_can_read_the_file_we_write() {
    let dir = TempDir::new("forward-compat");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(720, 560)))
        .unwrap();
    // The older document shape (no search sections) must still deserialize from what we persisted.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    #[allow(dead_code)]
    struct OlderDocument {
        version: u32,
        revision: u32,
        #[serde(default)]
        preferences: UiStateSection,
        #[serde(default)]
        themes: UiStateSection,
        #[serde(default)]
        launcher_order: UiStateSection,
        #[serde(default)]
        control_order: UiStateSection,
    }
    let text = fs::read_to_string(dir.file()).unwrap();
    let older: OlderDocument = serde_json::from_str(&text).expect("older readers ignore new keys");
    assert_eq!(older.version, UI_STATE_VERSION);
    assert_eq!(older.revision, 1);
}

#[test]
fn the_schema_version_is_unchanged_because_the_change_is_additive() {
    assert_eq!(UI_STATE_VERSION, 1);
}

#[test]
fn a_read_only_newer_schema_still_refuses_new_section_writes() {
    let dir = TempDir::new("newer");
    fs::write(
        dir.file(),
        serde_json::to_vec(&json!({ "version": 2, "revision": 9 })).unwrap(),
    )
    .unwrap();
    let store = UiStateStore::new(dir.file());
    assert!(store.snapshot().unwrap().read_only);
    assert!(store
        .save(save(UiStateSectionName::SearchPanel, 0, panel(720, 560)))
        .is_err());
    assert!(store
        .migrate_if_absent(MigrateUiStateRequest {
            search_panel: Some(panel(720, 560)),
            ..Default::default()
        })
        .is_err());
}
