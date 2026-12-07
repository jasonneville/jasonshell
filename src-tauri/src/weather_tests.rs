//! Weather backend unit tests: input validation, Open-Meteo URL building, JSON parsing, error mapping, state write seam.
//!
//! UNWIRED on purpose. Wire at the bottom of `src/weather.rs`:
//!   `#[cfg(test)] #[path = "weather_tests.rs"] mod tests;`
//! (`src-tauri/tests/weather_wiring.rs` fails until this line exists.) Everything below is reached through `use super::*;`,
//! so each item must be visible in `weather.rs` (declare it there or `pub use` it from a `weather/` submodule). No network.
//!
//! Required API (names are load-bearing; all `pub` or `pub(crate)`):
//!   * `const MAX_RESPONSE_BYTES: usize = 512 * 1024;`
//!   * `enum WeatherError { Offline, Timeout, BadResponse, InvalidInput, ShuttingDown }` (`Debug + Clone + Copy +
//!     PartialEq + Eq`) with `fn kind(&self) -> &'static str` ("offline" | "timeout" | "badResponse" | "invalidInput" |
//!     "shuttingDown") and `fn to_ipc(&self) -> IpcError`: code Offline -> Unavailable, Timeout -> Timeout, BadResponse ->
//!     Unavailable, InvalidInput -> Invalid, ShuttingDown -> Cancelled; `details["kind"]` is `kind()`; the message is a
//!     fixed sentence that never contains a URL, the query or coordinates.
//!   * `struct WeatherCity` / `struct WeatherForecast` / `struct WeatherState`: `Serialize + Deserialize + specta::Type`,
//!     `#[serde(rename_all = "camelCase")]`; `WeatherState` also `deny_unknown_fields`.
//!   * `fn validate_query(raw: &str) -> Result<String, WeatherError>`: trimmed, 2..=80 chars (chars, not bytes), no control
//!     characters, else `InvalidInput`.
//!   * `fn validate_coordinates(latitude: f64, longitude: f64) -> Result<(), WeatherError>`: finite, -90..=90, -180..=180.
//!   * `fn geocode_url(query: &str) -> String`, `fn forecast_url(latitude: f64, longitude: f64) -> String`,
//!     `fn air_quality_url(latitude: f64, longitude: f64) -> String` (fixed hosts, percent-encoded values).
//!   * `fn parse_geocoding(body: &[u8]) -> Result<Vec<WeatherCity>, WeatherError>`
//!   * `fn parse_forecast(body: &[u8], now_ms: i64) -> Result<WeatherForecast, WeatherError>` (`aqi` is `None` here)
//!   * `fn parse_air_quality(body: &[u8]) -> Option<u16>` (never fails the forecast)
//!   * `fn apply_weather_state(store: &crate::ui_state::UiStateStore, value: serde_json::Value,
//!     expected_revision: Option<u64>) -> Result<u64, IpcError>`: what `save_weather_state` does inside
//!     `run_blocking_ipc`: validates, writes ONLY the `weather` section, returns the new section revision. `Some(rev)` is
//!     a compare-and-swap (wrong revision -> `Stale`); `None` writes over whatever is current (bounded retry).

use super::*;
use crate::ipc::{IpcError, IpcErrorCode};
use serde_json::{json, Value};

// ---- fixtures ---------------------------------------------------------------------------------

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

fn geocode_hit(id: u64, name: &str) -> Value {
    json!({
        "id": id, "name": name, "latitude": 47.60621, "longitude": -122.33207, "elevation": 56.0,
        "feature_code": "PPLA2", "country_code": "US", "admin1_id": 5815135, "timezone": "America/Los_Angeles",
        "population": 737015, "country_id": 6252001, "country": "United States", "admin1": "Washington"
    })
}

fn geocoding_body(results: Vec<Value>) -> Vec<u8> {
    bytes(&json!({ "results": results, "generationtime_ms": 0.6 }))
}

fn pad(n: usize) -> String {
    format!("{n:02}")
}

/// A valid Open-Meteo forecast: 6 days of hourly data from midnight, `current.time` 14:15 on 2026-12-07 (Seattle, UTC-8).
fn forecast_json() -> Value {
    let hours = 6 * 24;
    let day = |index: usize| format!("2026-12-{}", pad(7 + index));
    let hourly_time: Vec<String> = (0..hours)
        .map(|h| format!("{}T{}:00", day(h / 24), pad(h % 24)))
        .collect();
    let temps: Vec<f64> = (0..hours).map(|h| 10.0 + h as f64 * 0.5).collect();
    let codes: Vec<u32> = (0..hours)
        .map(|h| if h % 2 == 0 { 3 } else { 61 })
        .collect();
    let probs: Vec<u32> = (0..hours).map(|h| (h as u32 * 3) % 101).collect();
    json!({
        "latitude": 47.6, "longitude": -122.3, "generationtime_ms": 0.4,
        "utc_offset_seconds": -28800, "timezone": "America/Los_Angeles", "timezone_abbreviation": "PST",
        "current": {
            "time": "2026-12-07T14:15", "interval": 900,
            "temperature_2m": 20.3, "apparent_temperature": 18.1, "relative_humidity_2m": 55,
            "weather_code": 61, "is_day": 1, "wind_speed_10m": 14.2, "wind_direction_10m": 225,
            "wind_gusts_10m": 24.4, "uv_index": 4.1
        },
        "hourly": { "time": hourly_time, "temperature_2m": temps, "weather_code": codes, "precipitation_probability": probs },
        "daily": {
            "time": (0..6).map(day).collect::<Vec<_>>(),
            "weather_code": [61, 3, 0, 2, 63, 71],
            "temperature_2m_max": [22.0, 15.0, 19.0, 17.0, 14.0, 3.0],
            "temperature_2m_min": [12.0, 9.0, 5.0, 8.0, 10.0, -2.0],
            "sunrise": (0..6).map(|i| format!("{}T07:46", day(i))).collect::<Vec<_>>(),
            "sunset": (0..6).map(|i| format!("{}T16:18", day(i))).collect::<Vec<_>>()
        },
        "minutely_15": {
            "time": (0..8).map(|i| format!("2026-12-07T{}:{}", pad(14 + (i * 15 + 15) / 60), pad((i * 15 + 15) % 60))).collect::<Vec<_>>(),
            "precipitation": [0.8, 0.5, 0.0, 0.0, 0.0, 0.0, 0.1, 0.2]
        }
    })
}

const NOW: i64 = 1_796_682_000_000;

fn parsed() -> Value {
    serde_json::to_value(
        parse_forecast(&bytes(&forecast_json()), NOW).expect("valid forecast parses"),
    )
    .unwrap()
}

// ---- input validation -------------------------------------------------------------------------

#[test]
fn queries_are_trimmed_and_bounded_in_characters() {
    assert_eq!(validate_query(" Seattle ").unwrap(), "Seattle");
    assert_eq!(validate_query("ab").unwrap(), "ab");
    assert_eq!(validate_query("  ab  ").unwrap(), "ab");
    assert_eq!(validate_query("Zürich").unwrap(), "Zürich");
    assert_eq!(validate_query("São Paulo").unwrap(), "São Paulo");
    assert_eq!(validate_query(&"a".repeat(80)).unwrap().chars().count(), 80);
    assert_eq!(
        validate_query(&"é".repeat(80)).unwrap().chars().count(),
        80,
        "80 chars of 2 bytes each is fine"
    );
    for bad in ["", " ", "   ", "a", " a ", &"a".repeat(81), &"é".repeat(81)] {
        assert_eq!(
            validate_query(bad),
            Err(WeatherError::InvalidInput),
            "{bad:?}"
        );
    }
}

#[test]
fn queries_with_control_characters_are_refused() {
    for bad in [
        "Sea\u{0}ttle",
        "a\nb",
        "a\rb",
        "a\tb",
        "\u{7}ab",
        "ab\u{1b}[31m",
        "a\u{7f}b",
        "a\u{85}b",
    ] {
        assert_eq!(
            validate_query(bad),
            Err(WeatherError::InvalidInput),
            "{bad:?}"
        );
    }
}

#[test]
fn coordinates_must_be_finite_and_in_range() {
    for (lat, lon) in [
        (0.0, 0.0),
        (90.0, 180.0),
        (-90.0, -180.0),
        (47.6062, -122.3321),
    ] {
        assert_eq!(validate_coordinates(lat, lon), Ok(()), "{lat} {lon}");
    }
    for (lat, lon) in [
        (90.0001, 0.0),
        (-90.0001, 0.0),
        (0.0, 180.0001),
        (0.0, -180.0001),
        (1e9, 0.0),
        (0.0, 1e9),
        (f64::NAN, 0.0),
        (0.0, f64::NAN),
        (f64::INFINITY, 0.0),
        (0.0, f64::NEG_INFINITY),
    ] {
        assert_eq!(
            validate_coordinates(lat, lon),
            Err(WeatherError::InvalidInput),
            "{lat} {lon}"
        );
    }
}

// ---- URLs -------------------------------------------------------------------------------------

#[test]
fn the_geocoding_url_is_fixed_and_encodes_the_query() {
    assert_eq!(
        geocode_url("Seattle"),
        "https://geocoding-api.open-meteo.com/v1/search?name=Seattle&count=8&language=en&format=json"
    );
    let url = geocode_url("São Paulo");
    assert!(
        url.starts_with("https://geocoding-api.open-meteo.com/v1/search?name=S%C3%A3o"),
        "{url}"
    );
    assert!(url.contains("%20Paulo") || url.contains("+Paulo"), "{url}");
    assert!(url.ends_with("&count=8&language=en&format=json"), "{url}");
    assert!(!url.contains(' '));
}

#[test]
fn a_hostile_query_cannot_add_parameters_or_change_the_host() {
    for query in [
        "a&count=99#frag",
        "x?y=1",
        "a=b&format=csv",
        "../../etc",
        "a b&&c",
        "evil.com/@x",
        "%00",
    ] {
        let url = geocode_url(query);
        assert!(
            url.starts_with("https://geocoding-api.open-meteo.com/v1/search?name="),
            "{url}"
        );
        let (_, params) = url.split_once('?').unwrap();
        assert_eq!(
            params.split('&').count(),
            4,
            "exactly name, count, language, format: {url}"
        );
        assert!(!params.contains('#'), "{url}");
        assert_eq!(params.matches("count=").count(), 1, "{url}");
        assert_eq!(params.matches("format=").count(), 1, "{url}");
        assert!(!params.split('&').next().unwrap().contains("?"), "{url}");
    }
}

#[test]
fn the_forecast_url_asks_for_exactly_the_contract_fields() {
    let url = forecast_url(47.6062, -122.3321).replace("%2C", ",");
    assert!(
        url.starts_with("https://api.open-meteo.com/v1/forecast?"),
        "{url}"
    );
    for part in [
        "latitude=47.6062",
        "longitude=-122.3321",
        "timezone=auto",
        "forecast_days=6",
        "current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,wind_speed_10m,wind_direction_10m,wind_gusts_10m,uv_index",
        "hourly=temperature_2m,weather_code,precipitation_probability",
        "daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset",
        "minutely_15=precipitation",
        "forecast_minutely_15=8",
        "wind_speed_unit=kmh",
    ] {
        assert!(url.contains(part), "missing `{part}` in {url}");
    }
    assert!(!url.contains(' '));
    assert!(!url.contains("e-") && !url.contains("NaN") && !url.contains("inf"));
}

#[test]
fn the_air_quality_url_is_fixed_and_optional_fields_only() {
    let url = air_quality_url(47.6062, -122.3321);
    assert!(
        url.starts_with("https://air-quality-api.open-meteo.com/v1/air-quality?"),
        "{url}"
    );
    assert!(
        url.contains("latitude=47.6062") && url.contains("longitude=-122.3321"),
        "{url}"
    );
    assert!(url.contains("current=us_aqi"), "{url}");
}

// ---- geocoding parse --------------------------------------------------------------------------

#[test]
fn a_geocoding_hit_becomes_a_city_with_a_prefixed_id() {
    let cities = parse_geocoding(&geocoding_body(vec![geocode_hit(5809844, "Seattle")])).unwrap();
    assert_eq!(cities.len(), 1);
    assert_eq!(
        serde_json::to_value(&cities[0]).unwrap(),
        json!({
            "id": "om:5809844", "name": "Seattle", "admin1": "Washington", "country": "United States",
            "countryCode": "US", "latitude": 47.60621, "longitude": -122.33207, "timezone": "America/Los_Angeles"
        })
    );
}

#[test]
fn no_results_is_an_empty_list_not_an_error() {
    assert_eq!(
        parse_geocoding(br#"{"generationtime_ms":0.3}"#)
            .unwrap()
            .len(),
        0
    );
    assert_eq!(parse_geocoding(&geocoding_body(vec![])).unwrap().len(), 0);
}

#[test]
fn a_missing_admin1_is_null() {
    let mut hit = geocode_hit(1, "Monaco");
    hit.as_object_mut().unwrap().remove("admin1");
    let value =
        serde_json::to_value(&parse_geocoding(&geocoding_body(vec![hit])).unwrap()[0]).unwrap();
    assert_eq!(value["admin1"], Value::Null);
}

#[test]
fn entries_without_an_id_name_or_valid_coordinates_are_dropped_and_the_rest_kept() {
    let mut no_id = geocode_hit(2, "NoId");
    no_id.as_object_mut().unwrap().remove("id");
    let mut no_name = geocode_hit(3, "x");
    no_name.as_object_mut().unwrap().remove("name");
    let mut no_lat = geocode_hit(4, "NoLat");
    no_lat.as_object_mut().unwrap().remove("latitude");
    let mut bad_lat = geocode_hit(5, "BadLat");
    bad_lat["latitude"] = json!(123.0);
    let mut bad_lon = geocode_hit(6, "BadLon");
    bad_lon["longitude"] = json!(-300.0);
    let mut string_lat = geocode_hit(7, "StringLat");
    string_lat["latitude"] = json!("47");
    let mut empty_name = geocode_hit(8, "");
    empty_name["name"] = json!("   ");
    let cities = parse_geocoding(&geocoding_body(vec![
        no_id,
        no_name,
        no_lat,
        bad_lat,
        bad_lon,
        string_lat,
        empty_name,
        geocode_hit(9, "Good"),
    ]))
    .unwrap();
    let ids: Vec<Value> = cities
        .iter()
        .map(|c| serde_json::to_value(c).unwrap()["id"].clone())
        .collect();
    assert_eq!(ids, vec![json!("om:9")]);
}

#[test]
fn strings_lose_control_characters_and_are_cut_to_100_chars() {
    let mut hit = geocode_hit(10, "Sea\u{7}ttle\u{0}");
    hit["admin1"] = json!("Wash\nington");
    hit["country"] = json!("é".repeat(150));
    let value =
        serde_json::to_value(&parse_geocoding(&geocoding_body(vec![hit])).unwrap()[0]).unwrap();
    assert_eq!(value["name"], "Seattle");
    assert_eq!(value["admin1"], "Washington");
    assert_eq!(value["country"].as_str().unwrap().chars().count(), 100);
    for key in ["name", "admin1", "country", "countryCode", "timezone"] {
        let text = value[key].as_str().unwrap();
        assert!(
            text.chars().count() <= 100 && !text.chars().any(char::is_control),
            "{key}: {text:?}"
        );
    }
}

#[test]
fn hostile_text_is_kept_as_inert_text() {
    let hit = geocode_hit(11, "<img src=x onerror=alert(1)>");
    let cities = parse_geocoding(&geocoding_body(vec![hit])).unwrap();
    assert_eq!(
        serde_json::to_value(&cities[0]).unwrap()["name"],
        "<img src=x onerror=alert(1)>"
    );
}

#[test]
fn at_most_eight_cities_and_no_duplicate_ids_come_back() {
    let many: Vec<Value> = (0..20).map(|n| geocode_hit(100 + n, "Town")).collect();
    assert_eq!(parse_geocoding(&geocoding_body(many)).unwrap().len(), 8);
    let duplicates = parse_geocoding(&geocoding_body(vec![
        geocode_hit(1, "A"),
        geocode_hit(1, "A again"),
        geocode_hit(2, "B"),
    ]))
    .unwrap();
    assert_eq!(duplicates.len(), 2);
}

#[test]
fn geocoding_garbage_is_a_bad_response() {
    for body in [
        &b""[..],
        b"not json",
        b"[]",
        b"null",
        b"42",
        br#"{"results":"x"}"#,
        br#"{"results":{"a":1}}"#,
        &[0xff, 0xfe, 0x00],
    ] {
        assert_eq!(
            parse_geocoding(body).map(|c| c.len()),
            Err(WeatherError::BadResponse),
            "{:?}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn an_oversized_body_is_refused_before_parsing() {
    assert_eq!(MAX_RESPONSE_BYTES, 512 * 1024);
    let mut body = geocoding_body(vec![geocode_hit(1, "Seattle")]);
    body.extend(std::iter::repeat(b' ').take(MAX_RESPONSE_BYTES));
    assert_eq!(
        parse_geocoding(&body).map(|c| c.len()),
        Err(WeatherError::BadResponse)
    );
    let mut forecast = bytes(&forecast_json());
    forecast.extend(std::iter::repeat(b' ').take(MAX_RESPONSE_BYTES));
    assert_eq!(
        parse_forecast(&forecast, NOW).map(|_| ()),
        Err(WeatherError::BadResponse)
    );
}

// ---- forecast parse ---------------------------------------------------------------------------

#[test]
fn the_current_block_is_mapped_with_camel_case_names() {
    let value = parsed();
    assert_eq!(value["fetchedAtMs"].as_i64(), Some(NOW));
    assert_eq!(value["timezone"], "America/Los_Angeles");
    assert_eq!(value["utcOffsetSeconds"].as_i64(), Some(-28800));
    assert_eq!(value["aqi"], Value::Null);
    let current = &value["current"];
    assert_eq!(current["tempC"].as_f64(), Some(20.3));
    assert_eq!(current["feelsC"].as_f64(), Some(18.1));
    assert_eq!(current["humidity"].as_f64(), Some(55.0));
    assert_eq!(current["weatherCode"].as_f64(), Some(61.0));
    assert_eq!(current["isDay"], true);
    assert_eq!(current["windKmh"].as_f64(), Some(14.2));
    assert_eq!(current["windDirDeg"].as_f64(), Some(225.0));
    assert_eq!(current["gustKmh"].as_f64(), Some(24.4));
    assert_eq!(current["uv"].as_f64(), Some(4.1));
}

#[test]
fn is_day_zero_is_night() {
    let mut body = forecast_json();
    body["current"]["is_day"] = json!(0);
    let value = serde_json::to_value(parse_forecast(&bytes(&body), NOW).unwrap()).unwrap();
    assert_eq!(value["current"]["isDay"], false);
}

#[test]
fn hourly_starts_at_the_current_local_hour_and_covers_twenty_four_hours() {
    let value = parsed();
    let hourly = value["hourly"].as_array().unwrap();
    assert_eq!(hourly.len(), 24);
    assert_eq!(hourly[0]["time"], "2026-12-07T14:00");
    assert_eq!(hourly[1]["time"], "2026-12-07T15:00");
    assert_eq!(hourly[23]["time"], "2026-12-08T13:00");
    assert_eq!(hourly[0]["tempC"], 17.0, "hour 14 of the series");
    assert_eq!(hourly[0]["weatherCode"].as_f64(), Some(3.0));
    assert_eq!(hourly[0]["precipProb"].as_f64(), Some(42.0));
    assert_eq!(hourly[1]["weatherCode"].as_f64(), Some(61.0));
}

#[test]
fn minutely_keeps_the_eight_quarter_hour_slots() {
    let value = parsed();
    let minutely = value["minutely"].as_array().unwrap();
    assert_eq!(minutely.len(), 8);
    assert_eq!(minutely[0]["precipMm"].as_f64(), Some(0.8));
    assert_eq!(minutely[6]["precipMm"].as_f64(), Some(0.1));
    assert!(minutely[0]["time"]
        .as_str()
        .unwrap()
        .starts_with("2026-12-07T"));
}

#[test]
fn daily_has_six_days_with_ranges_and_sun_times() {
    let value = parsed();
    let daily = value["daily"].as_array().unwrap();
    assert_eq!(daily.len(), 6);
    assert_eq!(daily[0]["date"], "2026-12-07");
    assert_eq!(daily[0]["weatherCode"].as_f64(), Some(61.0));
    assert_eq!(daily[0]["maxC"].as_f64(), Some(22.0));
    assert_eq!(daily[0]["minC"].as_f64(), Some(12.0));
    assert_eq!(daily[0]["sunrise"], "2026-12-07T07:46");
    assert_eq!(daily[0]["sunset"], "2026-12-07T16:18");
    assert_eq!(daily[5]["minC"].as_f64(), Some(-2.0));
    assert_eq!(daily[5]["date"], "2026-12-12");
}

#[test]
fn null_minutely_values_are_dry_and_null_probabilities_are_zero() {
    let mut body = forecast_json();
    body["minutely_15"]["precipitation"][1] = Value::Null;
    body["hourly"]["precipitation_probability"][14] = Value::Null;
    let value = serde_json::to_value(parse_forecast(&bytes(&body), NOW).unwrap()).unwrap();
    assert_eq!(value["minutely"][1]["precipMm"].as_f64(), Some(0.0));
    assert_eq!(value["hourly"][0]["precipProb"].as_f64(), Some(0.0));
}

#[test]
fn a_missing_or_malformed_required_block_is_a_bad_response() {
    for key in [
        "current",
        "hourly",
        "daily",
        "timezone",
        "utc_offset_seconds",
    ] {
        let mut body = forecast_json();
        body.as_object_mut().unwrap().remove(key);
        assert_eq!(
            parse_forecast(&bytes(&body), NOW).map(|_| ()),
            Err(WeatherError::BadResponse),
            "missing {key}"
        );
    }
    for (path, bad) in [
        ("current", json!("rain")),
        ("current", json!([])),
        ("hourly", json!(3)),
        ("daily", json!(null)),
    ] {
        let mut body = forecast_json();
        body[path] = bad;
        assert_eq!(
            parse_forecast(&bytes(&body), NOW).map(|_| ()),
            Err(WeatherError::BadResponse),
            "{path}"
        );
    }
    for field in [
        "temperature_2m",
        "weather_code",
        "is_day",
        "wind_speed_10m",
        "relative_humidity_2m",
    ] {
        let mut body = forecast_json();
        body["current"][field] = json!("x");
        assert_eq!(
            parse_forecast(&bytes(&body), NOW).map(|_| ()),
            Err(WeatherError::BadResponse),
            "current.{field}"
        );
    }
    let mut body = forecast_json();
    body["current"]
        .as_object_mut()
        .unwrap()
        .remove("temperature_2m");
    assert_eq!(
        parse_forecast(&bytes(&body), NOW).map(|_| ()),
        Err(WeatherError::BadResponse)
    );
}

#[test]
fn arrays_of_different_lengths_are_a_bad_response() {
    let mut body = forecast_json();
    body["hourly"]["temperature_2m"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert_eq!(
        parse_forecast(&bytes(&body), NOW).map(|_| ()),
        Err(WeatherError::BadResponse)
    );
    let mut body = forecast_json();
    body["daily"]["sunset"].as_array_mut().unwrap().pop();
    assert_eq!(
        parse_forecast(&bytes(&body), NOW).map(|_| ()),
        Err(WeatherError::BadResponse)
    );
}

#[test]
fn implausible_numbers_are_a_bad_response_not_clamped() {
    for (field, bad) in [
        ("temperature_2m", json!(900.0)),
        ("temperature_2m", json!(-900.0)),
        ("relative_humidity_2m", json!(500)),
        ("wind_direction_10m", json!(-5000.0)),
        ("uv_index", json!(-3.0)),
    ] {
        let mut body = forecast_json();
        body["current"][field] = bad;
        assert_eq!(
            parse_forecast(&bytes(&body), NOW).map(|_| ()),
            Err(WeatherError::BadResponse),
            "{field}"
        );
    }
}

#[test]
fn forecast_garbage_is_a_bad_response() {
    for body in [
        &b""[..],
        b"{}",
        b"[]",
        b"null",
        b"\"x\"",
        b"{\"current\":",
        &[0xff, 0xfe],
    ] {
        assert_eq!(
            parse_forecast(body, NOW).map(|_| ()),
            Err(WeatherError::BadResponse)
        );
    }
}

#[test]
fn the_forecast_wire_shape_has_no_extra_provider_fields() {
    let value = parsed();
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "aqi",
            "current",
            "daily",
            "fetchedAtMs",
            "hourly",
            "minutely",
            "timezone",
            "utcOffsetSeconds"
        ]
    );
    let mut current: Vec<&str> = value["current"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    current.sort_unstable();
    assert_eq!(
        current,
        [
            "feelsC",
            "gustKmh",
            "humidity",
            "isDay",
            "tempC",
            "uv",
            "weatherCode",
            "windDirDeg",
            "windKmh"
        ]
    );
}

// ---- air quality ------------------------------------------------------------------------------

#[test]
fn air_quality_reads_the_current_us_aqi() {
    assert_eq!(
        parse_air_quality(
            br#"{"current":{"time":"2026-12-07T14:00","interval":3600,"us_aqi":41}}"#
        ),
        Some(41)
    );
    assert_eq!(parse_air_quality(br#"{"current":{"us_aqi":0}}"#), Some(0));
    assert_eq!(
        parse_air_quality(br#"{"current":{"us_aqi":41.4}}"#),
        Some(41)
    );
    assert_eq!(
        parse_air_quality(br#"{"current":{"us_aqi":160}}"#),
        Some(160)
    );
}

#[test]
fn air_quality_problems_become_none_and_never_an_error() {
    for body in [
        &b""[..],
        b"garbage",
        b"{}",
        b"[]",
        b"null",
        br#"{"current":null}"#,
        br#"{"current":{}}"#,
        br#"{"current":{"us_aqi":null}}"#,
        br#"{"current":{"us_aqi":"41"}}"#,
        br#"{"current":{"us_aqi":-1}}"#,
        br#"{"current":{"us_aqi":1e99}}"#,
        &[0xff, 0xfe],
    ] {
        assert_eq!(
            parse_air_quality(body),
            None,
            "{:?}",
            String::from_utf8_lossy(body)
        );
    }
    let mut huge = br#"{"current":{"us_aqi":41}}"#.to_vec();
    huge.extend(std::iter::repeat(b' ').take(MAX_RESPONSE_BYTES));
    assert_eq!(
        parse_air_quality(&huge),
        None,
        "oversized bodies are not parsed"
    );
}

// ---- errors -----------------------------------------------------------------------------------

#[test]
fn error_kinds_and_ipc_mapping() {
    let table = [
        (WeatherError::Offline, "offline", IpcErrorCode::Unavailable),
        (WeatherError::Timeout, "timeout", IpcErrorCode::Timeout),
        (
            WeatherError::BadResponse,
            "badResponse",
            IpcErrorCode::Unavailable,
        ),
        (
            WeatherError::InvalidInput,
            "invalidInput",
            IpcErrorCode::Invalid,
        ),
        (
            WeatherError::ShuttingDown,
            "shuttingDown",
            IpcErrorCode::Cancelled,
        ),
    ];
    for (error, kind, code) in table {
        assert_eq!(error.kind(), kind);
        let ipc = error.to_ipc();
        assert_eq!(ipc.code, code, "{kind}");
        assert_eq!(
            ipc.details
                .as_ref()
                .and_then(|d| d.get("kind"))
                .map(String::as_str),
            Some(kind)
        );
        assert!(!ipc.message.is_empty());
        for leak in ["http", "open-meteo", "latitude", "longitude", "query="] {
            assert!(
                !ipc.message.to_lowercase().contains(leak),
                "{kind}: message leaks {leak}"
            );
        }
    }
}

// ---- wire types -------------------------------------------------------------------------------

#[test]
fn a_city_round_trips_through_its_camel_case_wire_shape() {
    let wire = json!({
        "id": "om:1", "name": "A", "admin1": null, "country": "B", "countryCode": "CC",
        "latitude": 1.5, "longitude": -2.5, "timezone": "UTC"
    });
    let city: WeatherCity = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(&city).unwrap(), wire);
}

#[test]
fn the_state_type_rejects_unknown_keys_missing_keys_and_bad_enums() {
    let ok = json!({ "version": 1, "cities": [], "defaultCityId": null, "activeCityId": null, "units": "auto", "lastTab": "media" });
    let state: WeatherState = serde_json::from_value(ok.clone()).unwrap();
    assert_eq!(serde_json::to_value(&state).unwrap(), ok);
    let mut extra = ok.clone();
    extra["extra"] = json!(1);
    assert!(serde_json::from_value::<WeatherState>(extra).is_err());
    let mut missing = ok.clone();
    missing.as_object_mut().unwrap().remove("units");
    assert!(serde_json::from_value::<WeatherState>(missing).is_err());
    for (key, bad) in [
        ("units", json!("kelvin")),
        ("lastTab", json!("news")),
        ("cities", json!("x")),
    ] {
        let mut value = ok.clone();
        value[key] = bad;
        assert!(
            serde_json::from_value::<WeatherState>(value).is_err(),
            "{key}"
        );
    }
}

// ---- state write seam -------------------------------------------------------------------------

struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-weather-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn store(&self) -> crate::ui_state::UiStateStore {
        crate::ui_state::UiStateStore::new(self.0.join("ui-state.json"))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn state_value(units: &str) -> Value {
    json!({ "version": 1, "cities": [], "defaultCityId": null, "activeCityId": null, "units": units, "lastTab": "weather" })
}

#[test]
fn apply_writes_only_the_weather_section_and_returns_the_new_revision() {
    let dir = TempFile::new("apply");
    let store = dir.store();
    assert_eq!(
        apply_weather_state(&store, state_value("metric"), Some(0)).unwrap(),
        1
    );
    assert_eq!(
        apply_weather_state(&store, state_value("imperial"), Some(1)).unwrap(),
        2
    );
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.weather.value, Some(state_value("imperial")));
    assert_eq!(snapshot.weather.revision, 2);
    assert_eq!(snapshot.preferences.revision, 0);
    assert_eq!(snapshot.themes.revision, 0);
    assert_eq!(snapshot.search_panel.revision, 0);
}

#[test]
fn a_wrong_expected_revision_is_stale_and_changes_nothing() {
    let dir = TempFile::new("stale");
    let store = dir.store();
    apply_weather_state(&store, state_value("metric"), Some(0)).unwrap();
    let error = apply_weather_state(&store, state_value("imperial"), Some(0)).expect_err("stale");
    assert_eq!(error.code, IpcErrorCode::Stale);
    assert_eq!(
        store.snapshot().unwrap().weather.value,
        Some(state_value("metric"))
    );
    let error =
        apply_weather_state(&store, state_value("imperial"), Some(7)).expect_err("future revision");
    assert_eq!(error.code, IpcErrorCode::Stale);
}

#[test]
fn no_expected_revision_writes_over_the_current_one() {
    let dir = TempFile::new("none");
    let store = dir.store();
    assert_eq!(
        apply_weather_state(&store, state_value("metric"), None).unwrap(),
        1
    );
    assert_eq!(
        apply_weather_state(&store, state_value("imperial"), None).unwrap(),
        2
    );
    assert_eq!(
        store.snapshot().unwrap().weather.value,
        Some(state_value("imperial"))
    );
}

#[test]
fn an_invalid_value_is_invalid_input_and_writes_nothing() {
    let dir = TempFile::new("invalid");
    let store = dir.store();
    let mut bad = state_value("metric");
    bad["extra"] = json!(true);
    let error: IpcError = apply_weather_state(&store, bad, Some(0)).expect_err("invalid");
    assert_eq!(error.code, IpcErrorCode::Invalid);
    assert_eq!(store.snapshot().unwrap().revision, 0);
    let error = apply_weather_state(&store, json!(null), None).expect_err("null");
    assert_eq!(error.code, IpcErrorCode::Invalid);
}
