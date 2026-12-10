//! `weather` UI-state section: exact-shape validation (reject, never clamp), city cap, unique ids, 16 KiB cap.
//!
//! UNWIRED on purpose. Wire inside `ui_state.rs` (it needs the module's private items):
//!   `#[cfg(test)] #[path = "ui_state_weather_tests.rs"] mod weather_tests;`
//! (`src-tauri/tests/weather_wiring.rs` fails until this line exists.) Required additions in `ui_state.rs`:
//!   * `UiStateSectionName::Weather` (camelCase `weather` on the wire), `Document.weather`, `UiStateSnapshot.weather`
//!     (`#[serde(default)]`, so an older file without the key still loads), the arms in `Document::section` /
//!     `section_mut` and in `validate_section`;
//!   * `const MAX_WEATHER_BYTES: usize = 16 * 1024;` and `const MAX_WEATHER_CITIES: usize = 10;`;
//!   * `fn validate_weather(value: &Value) -> Result<(), IpcError>` behind `validate_section` (every failure is
//!     `IpcErrorCode::Invalid`).
//! Accepted shape (the renderer sends exactly this, camelCase):
//!   `{ version: 1, cities: [WeatherCity; <=10], defaultCityId: string|null, activeCityId: string|null,
//!      units: "auto"|"metric"|"imperial", lastTab: "media"|"weather", radarSplit?: null | number in (0, 1) }`
//!   `WeatherCity = { id: "om:<digits>", name: non-empty string, admin1: string|null, country: string,
//!      countryCode: string, latitude: number in -90..=90, longitude: number in -180..=180, timezone: string }`
//!   Strings are at most 100 chars and carry no control characters; ids are unique; `defaultCityId` / `activeCityId`
//!   are null or the id of a saved city. No extra and no missing keys, at any level.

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
            "jasonshell-ui-state-weather-{name}-{}-{nanos}",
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
        section: UiStateSectionName::Weather,
        expected_revision: expected,
        value,
    }
}

fn city(n: u32) -> Value {
    json!({
        "id": format!("om:{}", 1000 + n),
        "name": format!("City {n}"),
        "admin1": format!("Region {n}"),
        "country": "Country",
        "countryCode": "CC",
        "latitude": 10.5,
        "longitude": -20.25,
        "timezone": "Europe/Berlin"
    })
}

fn state(cities: Vec<Value>) -> Value {
    json!({
        "version": 1,
        "cities": cities,
        "defaultCityId": null,
        "activeCityId": null,
        "units": "auto",
        "lastTab": "media"
    })
}

fn with(value: &Value, key: &str, replacement: Value) -> Value {
    let mut copy = value.clone();
    copy[key] = replacement;
    copy
}

fn with_city(value: &Value, key: &str, replacement: Value) -> Value {
    let mut copy = value.clone();
    copy["cities"][0][key] = replacement;
    copy
}

fn rejected(value: Value) -> IpcError {
    let dir = TempDir::new("rejected");
    let store = UiStateStore::new(dir.file());
    let error = store
        .save(save(0, value.clone()))
        .expect_err(&format!("must be rejected: {value}"));
    assert_eq!(error.code, IpcErrorCode::Invalid, "{value}");
    assert_eq!(
        store.snapshot().unwrap().revision,
        0,
        "a rejected save changes nothing"
    );
    assert!(!dir.file().exists(), "a rejected save writes no file");
    error
}

fn accepted(value: Value) {
    let dir = TempDir::new("accepted");
    let store = UiStateStore::new(dir.file());
    let snapshot = store
        .save(save(0, value.clone()))
        .unwrap_or_else(|error| panic!("must be accepted: {value}: {error:?}"));
    assert_eq!(snapshot.weather.revision, 1);
    assert_eq!(snapshot.weather.value, Some(value));
}

// ---- wire -------------------------------------------------------------------------------------

#[test]
fn the_section_name_is_weather_on_the_wire_and_a_fresh_store_has_it_absent() {
    assert_eq!(
        serde_json::to_value(UiStateSectionName::Weather).unwrap(),
        "weather"
    );
    let request: SaveUiStateRequest = serde_json::from_value(json!({
        "section": "weather", "expectedRevision": 0, "value": state(vec![])
    }))
    .unwrap();
    assert_eq!(request.section, UiStateSectionName::Weather);
    let dir = TempDir::new("fresh");
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.weather.revision, 0);
    assert_eq!(snapshot.weather.value, None);
    assert!(snapshot.initial);
    assert!(serde_json::to_value(&snapshot)
        .unwrap()
        .get("weather")
        .is_some());
}

#[test]
fn caps_are_the_documented_ones() {
    assert_eq!(MAX_WEATHER_BYTES, 16 * 1024);
    assert_eq!(MAX_WEATHER_CITIES, 10);
}

// ---- valid values -----------------------------------------------------------------------------

#[test]
fn the_empty_default_state_is_valid() {
    accepted(state(vec![]));
}

#[test]
fn a_full_valid_state_saves_and_survives_a_restart() {
    let cities: Vec<Value> = (1..=3).map(city).collect();
    let mut value = state(cities);
    value["defaultCityId"] = json!("om:1002");
    value["activeCityId"] = json!("om:1003");
    value["units"] = json!("imperial");
    value["lastTab"] = json!("weather");
    let dir = TempDir::new("restart");
    {
        let store = UiStateStore::new(dir.file());
        let snapshot = store.save(save(0, value.clone())).unwrap();
        assert_eq!(snapshot.weather.value, Some(value.clone()));
    }
    let reopened = UiStateStore::new(dir.file());
    assert_eq!(reopened.snapshot().unwrap().weather.value, Some(value));
}

#[test]
fn a_null_admin1_is_valid() {
    accepted(with_city(&state(vec![city(1)]), "admin1", json!(null)));
}

#[test]
fn exactly_ten_cities_fit_and_the_largest_legal_state_is_under_the_byte_cap() {
    accepted(state((1..=10).map(city).collect()));
    let long = "é".repeat(100);
    let big_city = |n: u32| {
        json!({
            "id": format!("om:{}", 100_000_000_000u64 + u64::from(n)),
            "name": long, "admin1": long, "country": long, "countryCode": long, "timezone": long,
            "latitude": -89.999999, "longitude": 179.999999
        })
    };
    let value = state((1..=10).map(big_city).collect());
    assert!(
        serde_json::to_vec(&value).unwrap().len() <= MAX_WEATHER_BYTES,
        "ten maximal cities must always fit the byte cap"
    );
    accepted(value);
}

#[test]
fn coordinate_and_string_boundaries_are_inclusive() {
    for (lat, lon) in [(90.0, 180.0), (-90.0, -180.0), (0.0, 0.0)] {
        let value = with_city(
            &with_city(&state(vec![city(1)]), "latitude", json!(lat)),
            "longitude",
            json!(lon),
        );
        accepted(value);
    }
    accepted(with_city(
        &state(vec![city(1)]),
        "name",
        json!("x".repeat(100)),
    ));
}

#[test]
fn each_enumerated_value_is_accepted() {
    for units in ["auto", "metric", "imperial"] {
        accepted(with(&state(vec![]), "units", json!(units)));
    }
    for tab in ["media", "weather", "news"] {
        accepted(with(&state(vec![]), "lastTab", json!(tab)));
    }
}

// ---- rejection, never clamping ----------------------------------------------------------------

#[test]
fn the_value_must_be_the_versioned_object_with_exactly_the_documented_keys() {
    for value in [
        json!(null),
        json!([]),
        json!("x"),
        json!(1),
        json!({}),
        with(&state(vec![]), "version", json!(2)),
        with(&state(vec![]), "version", json!("1")),
        with(&state(vec![]), "version", json!(1.5)),
        with(&state(vec![]), "extra", json!(true)),
    ] {
        rejected(value);
    }
    for missing in [
        "version",
        "cities",
        "defaultCityId",
        "activeCityId",
        "units",
        "lastTab",
    ] {
        let mut value = state(vec![]);
        value.as_object_mut().unwrap().remove(missing);
        rejected(value);
    }
}

#[test]
fn cities_must_be_an_array_of_at_most_ten() {
    rejected(with(&state(vec![]), "cities", json!({})));
    rejected(with(&state(vec![]), "cities", json!("x")));
    rejected(with(&state(vec![]), "cities", json!(null)));
    rejected(state((1..=11).map(city).collect()));
    rejected(state((1..=50).map(city).collect()));
}

#[test]
fn each_city_must_have_exactly_the_documented_keys_and_types() {
    rejected(state(vec![json!(null)]));
    rejected(state(vec![json!("om:1")]));
    rejected(state(vec![json!([])]));
    for missing in [
        "id",
        "name",
        "admin1",
        "country",
        "countryCode",
        "latitude",
        "longitude",
        "timezone",
    ] {
        let mut value = state(vec![city(1)]);
        value["cities"][0].as_object_mut().unwrap().remove(missing);
        rejected(value);
    }
    rejected(with_city(&state(vec![city(1)]), "population", json!(5)));
    for (key, bad) in [
        ("id", json!(5)),
        ("name", json!(5)),
        ("name", json!(null)),
        ("admin1", json!(5)),
        ("country", json!(null)),
        ("countryCode", json!(5)),
        ("timezone", json!(null)),
        ("latitude", json!("47")),
        ("longitude", json!(null)),
        ("latitude", json!(true)),
    ] {
        rejected(with_city(&state(vec![city(1)]), key, bad));
    }
}

#[test]
fn ids_must_be_provider_ids_and_unique() {
    for bad in [
        "", "om:", "om:abc", "om:1.5", "OM:1", "x:1", "1000", "om:-1", "om: 1", "om:1 ",
    ] {
        rejected(with_city(&state(vec![city(1)]), "id", json!(bad)));
    }
    let mut dup = city(2);
    dup["id"] = city(1)["id"].clone();
    rejected(state(vec![city(1), dup]));
    let mut twin = city(1);
    twin["name"] = json!("Same id, other name");
    rejected(state(vec![city(1), twin]));
}

#[test]
fn coordinates_out_of_range_are_rejected_not_clamped() {
    for (key, value) in [
        ("latitude", 90.0001),
        ("latitude", -90.0001),
        ("latitude", 1000.0),
        ("longitude", 180.0001),
        ("longitude", -180.0001),
        ("longitude", 360.0),
    ] {
        rejected(with_city(&state(vec![city(1)]), key, json!(value)));
    }
}

#[test]
fn strings_are_bounded_clean_and_the_name_is_not_empty() {
    for key in ["name", "admin1", "country", "countryCode", "timezone"] {
        rejected(with_city(
            &state(vec![city(1)]),
            key,
            json!("x".repeat(101)),
        ));
        rejected(with_city(&state(vec![city(1)]), key, json!("bad\u{0}char")));
        rejected(with_city(&state(vec![city(1)]), key, json!("line\nbreak")));
        rejected(with_city(&state(vec![city(1)]), key, json!("tab\there")));
    }
    rejected(with_city(&state(vec![city(1)]), "name", json!("")));
    rejected(with_city(&state(vec![city(1)]), "name", json!("   ")));
    // 100 chars is the limit in characters, not bytes: 101 two-byte chars are over, 100 are fine.
    rejected(with_city(
        &state(vec![city(1)]),
        "name",
        json!("é".repeat(101)),
    ));
    accepted(with_city(
        &state(vec![city(1)]),
        "name",
        json!("é".repeat(100)),
    ));
}

#[test]
fn default_and_active_ids_must_be_null_or_a_saved_city() {
    let two = state(vec![city(1), city(2)]);
    accepted(with(&two, "defaultCityId", json!("om:1002")));
    accepted(with(&two, "activeCityId", json!("om:1001")));
    for key in ["defaultCityId", "activeCityId"] {
        rejected(with(&two, key, json!("om:9999")));
        rejected(with(&two, key, json!("")));
        rejected(with(&two, key, json!(5)));
        rejected(with(&state(vec![]), key, json!("om:1001")));
    }
}

#[test]
fn units_and_last_tab_accept_only_their_enumerations() {
    for bad in [
        json!("kelvin"),
        json!("Metric"),
        json!(""),
        json!(null),
        json!(1),
        json!(true),
    ] {
        rejected(with(&state(vec![]), "units", bad));
    }
    for bad in [
        json!("News"),
        json!("Media"),
        json!(""),
        json!(null),
        json!(0),
        json!(["media"]),
    ] {
        rejected(with(&state(vec![]), "lastTab", bad));
    }
}

#[test]
fn an_oversized_value_is_refused_by_the_byte_cap_even_if_the_rest_looks_valid() {
    // The shape check already refuses unknown keys; the cap is the backstop for any future optional field, so a 20 KiB
    // padding string in an otherwise valid city must never be stored.
    let pad = "x".repeat(MAX_WEATHER_BYTES + 1);
    rejected(with_city(&state(vec![city(1)]), "timezone", json!(pad)));
    rejected(with(&state(vec![]), "units", json!(pad)));
}

// ---- radarSplit (optional radar/graph split share) ---------------------------------------------

#[test]
fn radar_split_is_optional_and_accepts_null_or_a_share_strictly_between_zero_and_one() {
    // A legacy six-key file stays valid.
    accepted(state(vec![]));
    for share in [json!(null), json!(0.5), json!(0.0001), json!(0.9999)] {
        accepted(with(&state(vec![city(1)]), "radarSplit", share));
    }
}

#[test]
fn radar_split_rejects_out_of_range_and_non_numbers_never_clamping() {
    for bad in [
        json!(0),
        json!(0.0),
        json!(1),
        json!(1.0),
        json!(-0.1),
        json!(1.0001),
        json!(42),
        json!("0.5"),
        json!(true),
        json!([0.5]),
        json!({}),
    ] {
        rejected(with(&state(vec![]), "radarSplit", bad));
    }
}

#[test]
fn radar_split_does_not_open_the_door_to_other_extra_keys() {
    let mut value = with(&state(vec![]), "radarSplit", json!(0.4));
    value["extra"] = json!(1);
    rejected(value);
    let mut missing = with(&state(vec![]), "radarSplit", json!(0.4));
    missing.as_object_mut().unwrap().remove("units");
    rejected(missing);
}

#[test]
fn radar_split_survives_a_restart() {
    let value = with(&state(vec![city(1)]), "radarSplit", json!(0.37));
    let dir = TempDir::new("radar-split-restart");
    {
        let store = UiStateStore::new(dir.file());
        store.save(save(0, value.clone())).unwrap();
    }
    let reopened = UiStateStore::new(dir.file());
    assert_eq!(reopened.snapshot().unwrap().weather.value, Some(value));
}

// ---- store behaviour --------------------------------------------------------------------------

#[test]
fn a_weather_save_leaves_every_other_section_alone_and_bumps_the_document_revision() {
    let dir = TempDir::new("isolated");
    let store = UiStateStore::new(dir.file());
    let snapshot = store.save(save(0, state(vec![city(1)]))).unwrap();
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.weather.revision, 1);
    assert_eq!(snapshot.preferences.revision, 0);
    assert_eq!(snapshot.themes.revision, 0);
    assert_eq!(snapshot.search_usage.revision, 0);
    assert_eq!(snapshot.search_panel.revision, 0);
    assert_eq!(snapshot.preferences.value, None);
}

#[test]
fn saves_are_compare_and_swap_per_section() {
    let dir = TempDir::new("cas");
    let store = UiStateStore::new(dir.file());
    store.save(save(0, state(vec![city(1)]))).unwrap();
    let error = store
        .save(save(0, state(vec![city(2)])))
        .expect_err("a second writer on the old revision loses");
    assert_eq!(error.code, IpcErrorCode::Stale);
    assert_eq!(
        store.snapshot().unwrap().weather.value,
        Some(state(vec![city(1)]))
    );
    let snapshot = store.save(save(1, state(vec![city(2)]))).unwrap();
    assert_eq!(snapshot.weather.revision, 2);
}

#[test]
fn an_older_file_without_a_weather_key_still_loads_with_the_section_absent() {
    let dir = TempDir::new("older-file");
    {
        let store = UiStateStore::new(dir.file());
        store
            .save(SaveUiStateRequest {
                section: UiStateSectionName::ControlOrder,
                expected_revision: 0,
                value: json!(["a", "b"]),
            })
            .unwrap();
    }
    let mut raw: Value = serde_json::from_slice(&fs::read(dir.file()).unwrap()).unwrap();
    raw.as_object_mut().unwrap().remove("weather");
    fs::write(dir.file(), serde_json::to_vec(&raw).unwrap()).unwrap();
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.weather.value, None);
    assert_eq!(snapshot.control_order.value, Some(json!(["a", "b"])));
    assert!(!snapshot.read_only);
}
