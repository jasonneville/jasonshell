//! `panelGeometry` store: exact-shape validation, the merge used by commits and the one-time migration matrix.

use super::*;
use crate::ui_state::{SaveUiStateRequest, UiStateStore};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-panel-geometry-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("ui-state.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn doc(panels: Value) -> Value {
    json!({ "version": 1, "panels": panels })
}

fn save(section: UiStateSectionName, expected: u32, value: Value) -> SaveUiStateRequest {
    SaveUiStateRequest {
        section,
        expected_revision: expected,
        value,
    }
}

#[test]
fn accepts_every_panel_at_its_range_edges_with_and_without_a_center() {
    let ok = doc(json!({
        "terminal-panel": { "width": 480, "height": 240 },
        "command-panel": { "width": 1200, "height": 900, "centerX": -100000 },
        "settings-panel": { "width": 560, "height": 900, "centerX": 100000 },
        "process-manager": { "width": 1400, "height": 360, "centerX": 0 },
        "speech-history-panel": { "width": 320, "height": 280 },
        "island-panel": { "width": 380, "height": 600, "centerX": 960 },
        "search-panel": { "width": 420, "height": 900 },
    }));
    assert!(validate(&ok).is_ok());
    assert!(validate(&doc(json!({}))).is_ok());
}

#[test]
fn rejects_wrong_shape_labels_ranges_and_types() {
    let entry = |value: Value| doc(json!({ "terminal-panel": value }));
    for bad in [
        json!(null),
        json!([]),
        json!({ "version": 1 }),
        json!({ "panels": {} }),
        json!({ "version": 2, "panels": {} }),
        json!({ "version": "1", "panels": {} }),
        json!({ "version": 1, "panels": [] }),
        json!({ "version": 1, "panels": {}, "extra": 1 }),
        doc(json!({ "top-bar": { "width": 480, "height": 240 } })),
        doc(json!({ "audio-panel": { "width": 480, "height": 240 } })),
        entry(json!(null)),
        entry(json!({ "width": 479, "height": 240 })),
        entry(json!({ "width": 1601, "height": 240 })),
        entry(json!({ "width": 480, "height": 239 })),
        entry(json!({ "width": 480, "height": 1001 })),
        entry(json!({ "width": 480 })),
        entry(json!({ "height": 240 })),
        entry(json!({ "width": 480.0, "height": 240 })),
        entry(json!({ "width": "480", "height": 240 })),
        entry(json!({ "width": -480, "height": 240 })),
        entry(json!({ "width": 480, "height": 240, "extra": true })),
        entry(json!({ "width": 480, "height": 240, "centerX": 100001 })),
        entry(json!({ "width": 480, "height": 240, "centerX": -100001 })),
        entry(json!({ "width": 480, "height": 240, "centerX": 12.5 })),
        entry(json!({ "width": 480, "height": 240, "centerX": "5" })),
        entry(json!({ "width": 480, "height": 240, "centerX": null })),
    ] {
        assert!(validate(&bad).is_err(), "must be rejected: {bad}");
    }
}

#[test]
fn rejects_a_value_over_8_kib() {
    // Only seven labels exist, so size must come from a bloated (still invalid-keyed) entry.
    let mut panels = Map::new();
    panels.insert("x".repeat(9 * 1024), json!({ "width": 480, "height": 240 }));
    assert!(validate(&doc(Value::Object(panels))).is_err());
}

#[test]
fn stored_from_reads_one_panel_and_ignores_invalid_documents() {
    let value = doc(json!({
        "island-panel": { "width": 500, "height": 700, "centerX": 321 },
        "terminal-panel": { "width": 900, "height": 500 },
    }));
    assert_eq!(
        stored_from(&value, "island-panel"),
        Some(StoredPanel {
            width: 500,
            height: 700,
            center_x: Some(321)
        })
    );
    assert_eq!(
        stored_from(&value, "terminal-panel").unwrap().center_x,
        None
    );
    assert_eq!(stored_from(&value, "command-panel"), None);
    assert_eq!(stored_from(&value, "top-bar"), None);
    // A wrong version or top-level shape has no panels at all.
    assert_eq!(
        stored_from(
            &json!({ "version": 2, "panels": value["panels"] }),
            "island-panel"
        ),
        None
    );
    assert_eq!(stored_from(&json!("x"), "island-panel"), None);
}

fn mixed() -> Value {
    doc(json!({
        "island-panel": { "width": 500, "height": 700, "centerX": 12 },
        "terminal-panel": { "width": 1, "height": 1 },
        "command-panel": { "width": 500, "height": 400, "extra": true },
        "mystery-panel": { "width": 500, "height": 400 },
    }))
}

#[test]
fn a_bad_or_unknown_entry_does_not_hide_the_valid_ones_on_read() {
    let value = mixed();
    assert!(validate(&value).is_err(), "the write gate stays strict");
    assert_eq!(
        stored_from(&value, "island-panel"),
        Some(StoredPanel {
            width: 500,
            height: 700,
            center_x: Some(12)
        })
    );
    for dropped in ["terminal-panel", "command-panel", "mystery-panel"] {
        assert_eq!(stored_from(&value, dropped), None, "{dropped}");
    }
}

#[test]
fn a_commit_keeps_the_valid_entries_and_drops_only_the_bad_ones() {
    let section = UiStateSection {
        revision: 4,
        value: Some(mixed()),
    };
    let record = StoredPanel {
        width: 900,
        height: 500,
        center_x: None,
    };
    let value = merged(&section, "settings-panel", record).expect("rewrites the document");
    assert!(validate(&value).is_ok(), "the result is clean");
    assert_eq!(stored_from(&value, "settings-panel"), Some(record));
    assert_eq!(
        stored_from(&value, "island-panel"),
        Some(StoredPanel {
            width: 500,
            height: 700,
            center_x: Some(12)
        }),
        "the valid island entry survives"
    );
    let panels = value["panels"].as_object().unwrap();
    assert_eq!(
        panels.len(),
        2,
        "terminal, command and unknown entries are gone"
    );
}

#[test]
fn a_commit_of_a_panel_with_a_bad_stored_entry_replaces_just_that_entry() {
    let section = UiStateSection {
        revision: 2,
        value: Some(mixed()),
    };
    let record = StoredPanel {
        width: 900,
        height: 500,
        center_x: Some(-300),
    };
    let value = merged(&section, "terminal-panel", record).unwrap();
    assert_eq!(stored_from(&value, "terminal-panel"), Some(record));
    assert!(stored_from(&value, "island-panel").is_some());
    assert!(validate(&value).is_ok());
}

#[test]
fn merging_sets_one_panel_keeps_the_others_and_is_idempotent() {
    let first = StoredPanel {
        width: 900,
        height: 500,
        center_x: Some(700),
    };
    let mut section = UiStateSection::default();
    let written = merged(&section, "terminal-panel", first).expect("first write");
    assert!(validate(&written).is_ok());
    section.revision = 1;
    section.value = Some(written);
    assert_eq!(
        merged(&section, "terminal-panel", first),
        None,
        "same value"
    );

    let second = StoredPanel {
        width: 500,
        height: 600,
        center_x: None,
    };
    let both = merged(&section, "island-panel", second).expect("second panel");
    assert_eq!(stored_from(&both, "terminal-panel"), Some(first));
    assert_eq!(stored_from(&both, "island-panel"), Some(second));
    // Docking again drops the stored center.
    section.value = Some(both);
    let docked = StoredPanel {
        center_x: None,
        ..first
    };
    let redocked = merged(&section, "terminal-panel", docked).unwrap();
    assert_eq!(stored_from(&redocked, "terminal-panel"), Some(docked));
    assert!(redocked["panels"]["terminal-panel"]
        .get("centerX")
        .is_none());
}

#[test]
fn merging_replaces_an_invalid_stored_document() {
    let section = UiStateSection {
        revision: 3,
        value: Some(json!({ "garbage": true })),
    };
    let record = StoredPanel {
        width: 500,
        height: 600,
        center_x: None,
    };
    let value = merged(&section, "island-panel", record).unwrap();
    assert!(validate(&value).is_ok());
    assert_eq!(stored_from(&value, "island-panel"), Some(record));
}

fn entry_of(value: &Value, label: &str) -> Option<(u64, u64)> {
    let entry = value.get("panels")?.get(label)?;
    Some((
        entry.get("width")?.as_u64()?,
        entry.get("height")?.as_u64()?,
    ))
}

#[test]
fn migration_value_carries_island_search_and_command_sizes() {
    let value = migration_value(Some((500, 700)), Some((800, 600)), Some((600.0, 500.0))).unwrap();
    assert!(validate(&value).is_ok());
    assert_eq!(entry_of(&value, "island-panel"), Some((500, 700)));
    assert_eq!(entry_of(&value, "search-panel"), Some((800, 600)));
    assert_eq!(entry_of(&value, "command-panel"), Some((600, 500)));
    assert!(
        entry_of(&value, "terminal-panel").is_none(),
        "terminal has nothing to migrate"
    );
    assert!(value["panels"]["island-panel"].get("centerX").is_none());
}

#[test]
fn migration_command_size_is_rounded_and_clamped_into_bounds() {
    let tiny = migration_value(None, None, Some((50.0, 50.0))).unwrap();
    assert_eq!(entry_of(&tiny, "command-panel"), Some((416, 320)));
    let huge = migration_value(None, None, Some((99_999.0, 99_999.0))).unwrap();
    assert_eq!(entry_of(&huge, "command-panel"), Some((1200, 900)));
    let rounded = migration_value(None, None, Some((460.4, 420.5))).unwrap();
    assert_eq!(entry_of(&rounded, "command-panel"), Some((460, 421)));
    let negative = migration_value(None, None, Some((-5.0, f64::MAX))).unwrap();
    assert_eq!(entry_of(&negative, "command-panel"), Some((416, 900)));
}

#[test]
fn migration_skips_non_finite_command_sizes() {
    assert_eq!(migration_value(None, None, Some((f64::NAN, 420.0))), None);
    assert_eq!(migration_value(None, None, Some((460.0, f64::NAN))), None);
    assert_eq!(
        migration_value(None, None, Some((f64::INFINITY, 420.0))),
        None
    );
    // The other sources still migrate.
    let value = migration_value(Some((400, 650)), None, Some((f64::NAN, f64::NAN))).unwrap();
    assert_eq!(entry_of(&value, "island-panel"), Some((400, 650)));
    assert!(entry_of(&value, "command-panel").is_none());
}

#[test]
fn migration_value_is_none_without_any_source() {
    assert_eq!(migration_value(None, None, None), None);
}

#[test]
fn migration_plan_reads_the_old_sections_and_runs_only_once() {
    let dir = TempDir::new("plan");
    let store = UiStateStore::new(dir.file());
    store
        .save(save(
            UiStateSectionName::IslandPanel,
            0,
            json!({ "version": 1, "width": 520, "height": 720 }),
        ))
        .unwrap();
    store
        .save(save(
            UiStateSectionName::SearchPanel,
            0,
            json!({ "version": 1, "width": 900, "height": 700 }),
        ))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    let plan = migration_plan(&snapshot, Some((480.0, 380.0))).expect("plan");
    assert_eq!(entry_of(&plan, "island-panel"), Some((520, 720)));
    assert_eq!(entry_of(&plan, "search-panel"), Some((900, 700)));
    assert_eq!(entry_of(&plan, "command-panel"), Some((480, 380)));

    let after = store
        .save(save(UiStateSectionName::PanelGeometry, 0, plan.clone()))
        .unwrap();
    assert_eq!(after.panel_geometry.revision, 1);
    // Idempotent: the section was written, so nothing more is planned (and the old sections stay as they were).
    assert_eq!(migration_plan(&after, Some((480.0, 380.0))), None);
    assert_eq!(after.island_panel.revision, 1);
    assert_eq!(after.search_panel.revision, 1);
    assert_eq!(after.panel_geometry.value, Some(plan));
}

#[test]
fn migration_plan_leaves_an_existing_section_untouched() {
    let dir = TempDir::new("existing");
    let store = UiStateStore::new(dir.file());
    let mine = doc(json!({ "terminal-panel": { "width": 900, "height": 500 } }));
    store
        .save(save(UiStateSectionName::PanelGeometry, 0, mine.clone()))
        .unwrap();
    store
        .save(save(
            UiStateSectionName::IslandPanel,
            0,
            json!({ "version": 1, "width": 520, "height": 720 }),
        ))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    assert_eq!(migration_plan(&snapshot, Some((480.0, 380.0))), None);
    assert_eq!(snapshot.panel_geometry.value, Some(mine));
}

#[test]
fn migration_plan_ignores_invalid_old_sections() {
    let dir = TempDir::new("invalid-old");
    let store = UiStateStore::new(dir.file());
    let mut snapshot = store.snapshot().unwrap();
    snapshot.island_panel.value = Some(json!({ "version": 1, "width": 10, "height": 10 }));
    snapshot.search_panel.value = Some(json!("big"));
    assert_eq!(migration_plan(&snapshot, None), None);
}

#[test]
fn migration_plan_skips_a_read_only_store() {
    let dir = TempDir::new("read-only");
    std::fs::write(
        dir.file(),
        br#"{"version":2,"revision":9,"islandPanel":{"revision":1,"value":{"version":1,"width":500,"height":700}}}"#,
    )
    .unwrap();
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert!(snapshot.read_only);
    assert_eq!(migration_plan(&snapshot, Some((480.0, 380.0))), None);
}

#[test]
fn the_section_survives_a_restart_and_does_not_touch_other_sections() {
    let dir = TempDir::new("restart");
    let value = doc(json!({ "island-panel": { "width": 600, "height": 800, "centerX": -40 } }));
    {
        let store = UiStateStore::new(dir.file());
        let before = store.snapshot().unwrap();
        let after = store
            .save(save(UiStateSectionName::PanelGeometry, 0, value.clone()))
            .unwrap();
        assert_eq!(after.weather.revision, before.weather.revision);
        assert_eq!(after.island_panel.revision, 0);
        assert_eq!(after.search_panel.revision, 0);
    }
    let snapshot = UiStateStore::new(dir.file()).snapshot().unwrap();
    assert_eq!(snapshot.panel_geometry.value, Some(value));
}

#[test]
fn the_store_refuses_an_invalid_section_value() {
    let dir = TempDir::new("refuse");
    let store = UiStateStore::new(dir.file());
    let error = store
        .save(save(
            UiStateSectionName::PanelGeometry,
            0,
            doc(json!({ "terminal-panel": { "width": 1, "height": 1 } })),
        ))
        .unwrap_err();
    assert_eq!(error.code, crate::ipc::IpcErrorCode::Invalid);
    assert!(!dir.file().exists());
}

#[test]
fn the_generic_save_command_refuses_the_rust_owned_section_only() {
    use crate::ipc::IpcErrorCode;
    let error =
        crate::ui_state::refuse_rust_owned_section(UiStateSectionName::PanelGeometry).unwrap_err();
    assert_eq!(error.code, IpcErrorCode::Unauthorized);
    for section in [
        UiStateSectionName::Preferences,
        UiStateSectionName::Themes,
        UiStateSectionName::LauncherOrder,
        UiStateSectionName::ControlOrder,
        UiStateSectionName::SearchUsage,
        UiStateSectionName::SearchPanel,
        UiStateSectionName::Weather,
        UiStateSectionName::IslandPanel,
    ] {
        assert!(crate::ui_state::refuse_rust_owned_section(section).is_ok());
    }
}

#[test]
fn the_generic_migration_cannot_seed_the_rust_owned_section() {
    let dir = TempDir::new("migrate-refused");
    let store = UiStateStore::new(dir.file());
    let request: crate::ui_state::MigrateUiStateRequest = serde_json::from_value(json!({
        "panelGeometry": doc(json!({ "terminal-panel": { "width": 900, "height": 500 } })),
        "preferences": {},
    }))
    .unwrap();
    let (snapshot, changed, skipped) = store.migrate_if_absent(request).unwrap();
    assert!(changed, "the ordinary section still migrates");
    assert!(skipped.is_empty());
    assert_eq!(snapshot.panel_geometry.revision, 0);
    assert_eq!(snapshot.panel_geometry.value, None);
}

#[test]
fn the_internal_writer_still_stores_the_section() {
    let dir = TempDir::new("internal-writer");
    let store = UiStateStore::new(dir.file());
    let record = StoredPanel {
        width: 900,
        height: 500,
        center_x: Some(640),
    };
    let section = store.section(UiStateSectionName::PanelGeometry).unwrap();
    let value = merged(&section, "terminal-panel", record).unwrap();
    let saved = store
        .save(save(
            UiStateSectionName::PanelGeometry,
            section.revision,
            value,
        ))
        .unwrap();
    assert_eq!(saved.panel_geometry.revision, 1);
    assert_eq!(
        stored_from(
            saved.panel_geometry.value.as_ref().unwrap(),
            "terminal-panel"
        ),
        Some(record)
    );
}
