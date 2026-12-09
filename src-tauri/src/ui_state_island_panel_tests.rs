//! `islandPanel` UI-state section: exact-shape validation (reject, never clamp), range 380..=1600 x 600..=1200,
//! idempotent saves, independence from the weather section, and the cached-snapshot reader.
//!
//! Wired inside `ui_state.rs` (it needs the module's private items):
//!   `#[cfg(test)] #[path = "ui_state_island_panel_tests.rs"] mod island_panel_tests;`
//! Accepted shape: `{ version: 1, width: integer 380..=1600, height: integer 600..=1200 }`, no extra, no missing key.

use super::*;
use serde_json::json;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-ui-state-island-panel-{name}-{}-{nanos}",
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

fn save(expected: u32, value: Value) -> SaveUiStateRequest {
    SaveUiStateRequest {
        section: UiStateSectionName::IslandPanel,
        expected_revision: expected,
        value,
    }
}

fn size(width: u64, height: u64) -> Value {
    json!({ "version": 1, "width": width, "height": height })
}

fn rejected(value: Value) {
    let dir = TempDir::new("rejected");
    let store = UiStateStore::new(dir.file());
    let error = store
        .save(save(0, value.clone()))
        .expect_err(&format!("must be rejected: {value}"));
    assert_eq!(error.code, IpcErrorCode::Invalid, "{value}");
    assert_eq!(store.snapshot().unwrap().revision, 0, "{value}");
    assert!(!dir.file().exists(), "a rejected save writes no file");
}

fn accepted(value: Value) {
    let dir = TempDir::new("accepted");
    let store = UiStateStore::new(dir.file());
    let snapshot = store
        .save(save(0, value.clone()))
        .unwrap_or_else(|error| panic!("must be accepted: {value}: {error:?}"));
    assert_eq!(snapshot.island_panel.revision, 1);
    assert_eq!(snapshot.island_panel.value, Some(value));
}

#[test]
fn the_section_name_is_island_panel_on_the_wire_and_a_fresh_store_has_it_absent() {
    assert_eq!(
        serde_json::to_value(UiStateSectionName::IslandPanel).unwrap(),
        "islandPanel"
    );
    let request: SaveUiStateRequest = serde_json::from_value(json!({
        "section": "islandPanel", "expectedRevision": 0, "value": size(380, 600)
    }))
    .unwrap();
    assert_eq!(request.section, UiStateSectionName::IslandPanel);
    let dir = TempDir::new("fresh");
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.island_panel.revision, 0);
    assert_eq!(snapshot.island_panel.value, None);
    assert!(serde_json::to_value(&snapshot)
        .unwrap()
        .get("islandPanel")
        .is_some());
}

#[test]
fn every_range_boundary_is_accepted() {
    for (width, height) in [
        (380, 600),
        (1600, 1200),
        (380, 1200),
        (1600, 600),
        (760, 900),
        (1000, 1100),
        (555, 733),
    ] {
        accepted(size(width, height));
    }
}

#[test]
fn every_value_just_outside_the_range_is_rejected_never_clamped() {
    for (width, height) in [
        (379, 600),
        (1601, 600),
        (380, 599),
        (380, 1201),
        (0, 0),
        (u64::from(u32::MAX), 600),
        (380, u64::from(u32::MAX)),
    ] {
        rejected(size(width, height));
    }
}

#[test]
fn wrong_shapes_and_types_are_rejected() {
    rejected(json!(null));
    rejected(json!([]));
    rejected(json!("380x600"));
    rejected(json!({ "version": 1, "width": 380 }));
    rejected(json!({ "version": 1, "height": 600 }));
    rejected(json!({ "width": 380, "height": 600 }));
    rejected(json!({ "version": 2, "width": 380, "height": 600 }));
    rejected(json!({ "version": "1", "width": 380, "height": 600 }));
    rejected(json!({ "version": 1, "width": 380, "height": 600, "extra": true }));
    rejected(json!({ "version": 1, "width": "380", "height": 600 }));
    rejected(json!({ "version": 1, "width": 380.5, "height": 600 }));
    rejected(json!({ "version": 1, "width": -380, "height": 600 }));
    rejected(json!({ "version": 1, "width": null, "height": 600 }));
    rejected(json!({ "version": 1, "width": 380, "height": 600.5 }));
}

#[test]
fn a_saved_size_survives_a_restart_and_the_reader_returns_it() {
    let dir = TempDir::new("restart");
    {
        let store = UiStateStore::new(dir.file());
        store.save(save(0, size(640, 800))).unwrap();
    }
    let reopened = UiStateStore::new(dir.file());
    let snapshot = reopened.snapshot().unwrap();
    assert_eq!(saved_island_panel_size(&snapshot), Some((640, 800)));
}

#[test]
fn saving_the_same_size_twice_is_a_no_op_with_no_revision_bump() {
    let dir = TempDir::new("idempotent");
    let store = UiStateStore::new(dir.file());
    let first = store.save(save(0, size(500, 650 + 50))).unwrap();
    assert_eq!(first.island_panel.revision, 1);
    let again = store.save(save(1, size(500, 700))).unwrap();
    assert_eq!(again.island_panel.revision, 1, "same value, same revision");
    assert_eq!(
        again.revision, first.revision,
        "the document revision is untouched"
    );
    let changed = store.save(save(1, size(501, 700))).unwrap();
    assert_eq!(changed.island_panel.revision, 2);
}

#[test]
fn a_stale_revision_is_refused() {
    let dir = TempDir::new("stale");
    let store = UiStateStore::new(dir.file());
    store.save(save(0, size(500, 700))).unwrap();
    let error = store.save(save(0, size(520, 700))).unwrap_err();
    assert_eq!(error.code, IpcErrorCode::Stale);
}

#[test]
fn the_island_panel_section_does_not_bump_the_weather_or_search_panel_revisions() {
    let dir = TempDir::new("independent");
    let store = UiStateStore::new(dir.file());
    let before = store.snapshot().unwrap();
    let after = store.save(save(0, size(700, 850))).unwrap();
    assert_eq!(after.weather.revision, before.weather.revision);
    assert_eq!(after.weather.value, before.weather.value);
    assert_eq!(after.search_panel.revision, before.search_panel.revision);
    assert_eq!(after.preferences.revision, before.preferences.revision);
    assert_eq!(after.island_panel.revision, 1);
}

#[test]
fn the_reader_is_none_when_absent_or_invalid_and_never_clamps() {
    let mut snapshot = UiStateStore::new(TempDir::new("reader").file())
        .snapshot()
        .unwrap();
    assert_eq!(saved_island_panel_size(&snapshot), None, "absent");
    for value in [
        json!(null),
        json!("big"),
        json!({ "version": 1, "width": 379, "height": 600 }),
        json!({ "version": 1, "width": 380, "height": 1201 }),
        json!({ "version": 1, "width": 380 }),
        json!({ "version": 2, "width": 380, "height": 600 }),
        json!({ "version": 1, "width": 380, "height": 600, "extra": 1 }),
        json!({ "version": 1, "width": 380.0, "height": "600" }),
    ] {
        snapshot.island_panel.value = Some(value.clone());
        assert_eq!(saved_island_panel_size(&snapshot), None, "{value}");
    }
    snapshot.island_panel.value = Some(size(380, 600));
    assert_eq!(saved_island_panel_size(&snapshot), Some((380, 600)));
    snapshot.island_panel.value = Some(size(1600, 1200));
    assert_eq!(saved_island_panel_size(&snapshot), Some((1600, 1200)));
}

#[test]
fn an_older_file_without_the_section_still_loads() {
    let dir = TempDir::new("older");
    {
        let store = UiStateStore::new(dir.file());
        store.save(save(0, size(500, 700))).unwrap();
    }
    let text = fs::read_to_string(dir.file()).unwrap();
    let mut document: Value = serde_json::from_str(&text).unwrap();
    document.as_object_mut().unwrap().remove("islandPanel");
    fs::write(dir.file(), serde_json::to_string(&document).unwrap()).unwrap();
    let snapshot = UiStateStore::new(dir.file()).snapshot().unwrap();
    assert_eq!(snapshot.island_panel.revision, 0);
    assert_eq!(saved_island_panel_size(&snapshot), None);
}

#[test]
fn migration_never_seeds_the_island_panel_section() {
    let request: MigrateUiStateRequest = serde_json::from_value(json!({
        "islandPanel": size(500, 700)
    }))
    .unwrap();
    let dir = TempDir::new("migrate");
    let store = UiStateStore::new(dir.file());
    let (snapshot, changed, skipped) = store.migrate_if_absent(request).unwrap();
    assert!(!changed, "unknown migration keys seed nothing");
    assert!(skipped.is_empty());
    assert_eq!(snapshot.island_panel.revision, 0);
}
