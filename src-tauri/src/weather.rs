//! Island weather tab backend: city search and forecasts from Open-Meteo (no API key), and the saved-cities writer.
//!
//! Privacy: only a city query or rounded coordinates leave the machine, to the three fixed HTTPS hosts below. Nothing
//! about a request is logged or persisted; the only stored data is the user's saved cities (the `weather` UI-state
//! section, written through `save_weather_state`). Responses are size-capped, parsed defensively and re-shaped into
//! the wire types here, so the renderer never sees provider fields or provider text unsanitized.

use crate::ipc::{IpcError, IpcErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, WebviewWindow};

const GEOCODE_BASE: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST_BASE: &str = "https://api.open-meteo.com/v1/forecast";
const AIR_QUALITY_BASE: &str = "https://air-quality-api.open-meteo.com/v1/air-quality";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 3;
/// Largest response body that is read or parsed.
pub(crate) const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_QUERY_CHARS: usize = 80;
const MIN_QUERY_CHARS: usize = 2;
const MAX_TEXT_CHARS: usize = 100;
const MAX_SEARCH_RESULTS: usize = 8;
const HOURLY_POINTS: usize = 24;
const MINUTELY_POINTS: usize = 8;
const DAILY_POINTS: usize = 7;
/// Upper bound on hourly air-quality entries read (2 forecast days is 48).
const MAX_AIR_HOURS: usize = 400;
const MAX_TIME_CHARS: usize = 32;

// ---- errors -----------------------------------------------------------------------------------

/// What can go wrong with a weather request. Messages never carry a URL, the query or coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WeatherError {
    Offline,
    Timeout,
    BadResponse,
    InvalidInput,
    ShuttingDown,
}

impl WeatherError {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Timeout => "timeout",
            Self::BadResponse => "badResponse",
            Self::InvalidInput => "invalidInput",
            Self::ShuttingDown => "shuttingDown",
        }
    }

    pub(crate) fn to_ipc(self) -> IpcError {
        let (code, message) = match self {
            Self::Offline => (
                IpcErrorCode::Unavailable,
                "The weather service could not be reached",
            ),
            Self::Timeout => (IpcErrorCode::Timeout, "The weather service took too long"),
            Self::BadResponse => (
                IpcErrorCode::Unavailable,
                "The weather service sent an unusable answer",
            ),
            Self::InvalidInput => (IpcErrorCode::Invalid, "That weather request is not valid"),
            Self::ShuttingDown => (IpcErrorCode::Cancelled, "The shell is closing"),
        };
        IpcError::new(code, message).with_detail("kind", self.kind())
    }
}

impl From<WeatherError> for IpcError {
    fn from(error: WeatherError) -> Self {
        error.to_ipc()
    }
}

// ---- wire types -------------------------------------------------------------------------------

/// A searchable or saved city. `id` is `om:<geonames id>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WeatherCity {
    pub id: String,
    pub name: String,
    pub admin1: Option<String>,
    pub country: String,
    pub country_code: String,
    pub latitude: f64,
    pub longitude: f64,
    pub timezone: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum WeatherUnits {
    Auto,
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum WeatherTab {
    Media,
    Weather,
    News,
}

/// The persisted weather tab state (the `weather` UI-state section).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WeatherState {
    pub version: u32,
    pub cities: Vec<WeatherCity>,
    pub default_city_id: Option<String>,
    pub active_city_id: Option<String>,
    pub units: WeatherUnits,
    pub last_tab: WeatherTab,
    /// The graph's share of the Weather tab's radar/graph room (0 < x < 1); absent until the user moves the splitter.
    /// Absent keys keep legacy six-key files byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radar_split: Option<f64>,
}

impl Default for WeatherState {
    /// The state of a fresh install: no cities, automatic units, the media tab.
    fn default() -> Self {
        Self {
            version: 1,
            cities: Vec::new(),
            default_city_id: None,
            active_city_id: None,
            units: WeatherUnits::Auto,
            last_tab: WeatherTab::Media,
            radar_split: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CurrentWeather {
    pub temp_c: f64,
    pub feels_c: f64,
    pub humidity: f64,
    pub weather_code: u32,
    pub is_day: bool,
    pub wind_kmh: f64,
    pub wind_dir_deg: f64,
    pub gust_kmh: f64,
    pub uv: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HourlyPoint {
    /// Local ISO time without offset (`2026-12-07T14:00`).
    pub time: String,
    pub temp_c: f64,
    pub weather_code: u32,
    pub precip_prob: u32,
    pub feels_c: f64,
    pub is_day: bool,
    pub precip_mm: f64,
    pub wind_kmh: f64,
    pub gust_kmh: f64,
    pub wind_dir_deg: f64,
    pub uv: f64,
    pub humidity: Option<f64>,
    pub cloud: Option<f64>,
    /// US AQI for this hour, joined from the air-quality answer; `None` when that is missing.
    pub aqi: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MinutelyPoint {
    pub time: String,
    pub precip_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DailyPoint {
    pub date: String,
    pub weather_code: u32,
    pub min_c: f64,
    pub max_c: f64,
    /// Empty when the sun does not rise or set that day.
    pub sunrise: String,
    pub sunset: String,
    /// Peak precipitation chance of the day, 0 to 100; `None` when the provider sent none.
    pub precip_prob_max: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WeatherForecast {
    #[specta(type = f64)]
    pub fetched_at_ms: i64,
    pub timezone: String,
    pub utc_offset_seconds: i32,
    pub current: CurrentWeather,
    pub hourly: Vec<HourlyPoint>,
    pub minutely: Vec<MinutelyPoint>,
    pub daily: Vec<DailyPoint>,
    pub aqi: Option<u16>,
}

// ---- input validation and URLs ----------------------------------------------------------------

/// A city query: trimmed, 2 to 80 characters, no control characters.
pub(crate) fn validate_query(raw: &str) -> Result<String, WeatherError> {
    let query = raw.trim();
    let length = query.chars().count();
    if !(MIN_QUERY_CHARS..=MAX_QUERY_CHARS).contains(&length) || query.chars().any(char::is_control)
    {
        return Err(WeatherError::InvalidInput);
    }
    Ok(query.to_owned())
}

pub(crate) fn validate_coordinates(latitude: f64, longitude: f64) -> Result<(), WeatherError> {
    if latitude.is_finite()
        && longitude.is_finite()
        && (-90.0..=90.0).contains(&latitude)
        && (-180.0..=180.0).contains(&longitude)
    {
        Ok(())
    } else {
        Err(WeatherError::InvalidInput)
    }
}

/// Percent-encodes everything but RFC 3986 unreserved characters, so a value can never add a parameter.
fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// A coordinate rounded to 4 decimals (about 11 m), the precision the provider needs and no more.
fn coordinate(value: f64) -> String {
    let text = format!("{value:.4}");
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_owned(),
        _ => text,
    }
}

pub(crate) fn geocode_url(query: &str) -> String {
    format!(
        "{GEOCODE_BASE}?name={}&count={MAX_SEARCH_RESULTS}&language=en&format=json",
        encode_component(query)
    )
}

pub(crate) fn forecast_url(latitude: f64, longitude: f64) -> String {
    format!(
        "{FORECAST_BASE}?latitude={}&longitude={}&timezone=auto&forecast_days={DAILY_POINTS}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,wind_speed_10m,wind_direction_10m,wind_gusts_10m,uv_index\
         &hourly=temperature_2m,apparent_temperature,weather_code,is_day,precipitation_probability,precipitation,wind_speed_10m,wind_direction_10m,wind_gusts_10m,uv_index,relative_humidity_2m,cloud_cover\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max\
         &minutely_15=precipitation&forecast_minutely_15={MINUTELY_POINTS}&wind_speed_unit=kmh",
        coordinate(latitude),
        coordinate(longitude)
    )
}

pub(crate) fn air_quality_url(latitude: f64, longitude: f64) -> String {
    format!(
        "{AIR_QUALITY_BASE}?latitude={}&longitude={}&timezone=auto&forecast_days=2&current=us_aqi&hourly=us_aqi",
        coordinate(latitude),
        coordinate(longitude)
    )
}

// ---- parsing ----------------------------------------------------------------------------------

fn parse_object(body: &[u8]) -> Result<Map<String, Value>, WeatherError> {
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(WeatherError::BadResponse);
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(WeatherError::BadResponse),
    }
}

/// Provider text made safe: control characters dropped, at most 100 characters, trimmed.
fn clean_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn city_from(entry: &Value) -> Option<WeatherCity> {
    let entry = entry.as_object()?;
    let id = entry.get("id")?.as_u64()?;
    let name = clean_text(entry.get("name")?.as_str()?);
    let latitude = entry.get("latitude").filter(|v| v.is_number())?.as_f64()?;
    let longitude = entry.get("longitude").filter(|v| v.is_number())?.as_f64()?;
    if name.is_empty() || validate_coordinates(latitude, longitude).is_err() {
        return None;
    }
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(clean_text)
            .unwrap_or_default()
    };
    Some(WeatherCity {
        id: format!("om:{id}"),
        name,
        admin1: Some(text("admin1")).filter(|admin1| !admin1.is_empty()),
        country: text("country"),
        country_code: text("country_code"),
        latitude,
        longitude,
        timezone: text("timezone"),
    })
}

pub(crate) fn parse_geocoding(body: &[u8]) -> Result<Vec<WeatherCity>, WeatherError> {
    let root = parse_object(body)?;
    let results = match root.get("results") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(results)) => results,
        Some(_) => return Err(WeatherError::BadResponse),
    };
    let mut cities: Vec<WeatherCity> = Vec::new();
    for city in results.iter().filter_map(city_from) {
        if cities.len() >= MAX_SEARCH_RESULTS {
            break;
        }
        if !cities.iter().any(|known| known.id == city.id) {
            cities.push(city);
        }
    }
    Ok(cities)
}

/// An optional number: absent or null is `None`; a non-number or a value outside `min..=max` is a bad response.
fn number(
    object: &Map<String, Value>,
    key: &str,
    min: f64,
    max: f64,
) -> Result<Option<f64>, WeatherError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|n| n.is_finite() && (min..=max).contains(n))
            .map(Some)
            .ok_or(WeatherError::BadResponse),
        Some(_) => Err(WeatherError::BadResponse),
    }
}

fn required(
    object: &Map<String, Value>,
    key: &str,
    min: f64,
    max: f64,
) -> Result<f64, WeatherError> {
    number(object, key, min, max)?.ok_or(WeatherError::BadResponse)
}

fn block<'a>(
    root: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a Map<String, Value>, WeatherError> {
    root.get(key)
        .and_then(Value::as_object)
        .ok_or(WeatherError::BadResponse)
}

fn array<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a [Value], WeatherError> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or(WeatherError::BadResponse)
}

fn time_text(value: &Value) -> Result<String, WeatherError> {
    value
        .as_str()
        .filter(|text| text.chars().count() <= MAX_TIME_CHARS)
        .map(clean_text)
        .ok_or(WeatherError::BadResponse)
}

/// A number inside an array entry; null counts as absent.
fn entry_number(value: &Value, min: f64, max: f64) -> Result<Option<f64>, WeatherError> {
    match value {
        Value::Null => Ok(None),
        Value::Number(n) => n
            .as_f64()
            .filter(|n| n.is_finite() && (min..=max).contains(n))
            .map(Some)
            .ok_or(WeatherError::BadResponse),
        _ => Err(WeatherError::BadResponse),
    }
}

fn same_length(arrays: &[&[Value]]) -> Result<usize, WeatherError> {
    let length = arrays.first().map_or(0, |a| a.len());
    if arrays.iter().all(|a| a.len() == length) {
        Ok(length)
    } else {
        Err(WeatherError::BadResponse)
    }
}

const TEMP_RANGE: (f64, f64) = (-150.0, 80.0);

fn parse_current(current: &Map<String, Value>) -> Result<CurrentWeather, WeatherError> {
    let temp_c = required(current, "temperature_2m", TEMP_RANGE.0, TEMP_RANGE.1)?;
    let wind_kmh = required(current, "wind_speed_10m", 0.0, 500.0)?;
    Ok(CurrentWeather {
        temp_c,
        feels_c: number(current, "apparent_temperature", -200.0, 120.0)?.unwrap_or(temp_c),
        humidity: required(current, "relative_humidity_2m", 0.0, 100.0)?,
        weather_code: required(current, "weather_code", 0.0, 999.0)? as u32,
        is_day: required(current, "is_day", 0.0, 1.0)? != 0.0,
        wind_kmh,
        wind_dir_deg: number(current, "wind_direction_10m", 0.0, 360.0)?.unwrap_or(0.0),
        gust_kmh: number(current, "wind_gusts_10m", 0.0, 600.0)?.unwrap_or(wind_kmh),
        uv: number(current, "uv_index", 0.0, 30.0)?.unwrap_or(0.0),
    })
}

/// An optional array: absent or null is `None`; any non-array is a bad response.
fn optional_array<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a [Value]>, WeatherError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(values)) => Ok(Some(values.as_slice())),
        Some(_) => Err(WeatherError::BadResponse),
    }
}

/// Entry `index` of an optional array as a number in `min..=max`; an absent array or a null entry is `None`.
fn optional_at(
    values: Option<&[Value]>,
    index: usize,
    min: f64,
    max: f64,
) -> Result<Option<f64>, WeatherError> {
    match values {
        Some(values) => entry_number(&values[index], min, max),
        None => Ok(None),
    }
}

fn parse_hourly(
    hourly: &Map<String, Value>,
    current_time: Option<&str>,
) -> Result<Vec<HourlyPoint>, WeatherError> {
    let times = array(hourly, "time")?;
    let temps = array(hourly, "temperature_2m")?;
    let codes = array(hourly, "weather_code")?;
    let probabilities = optional_array(hourly, "precipitation_probability")?;
    let feels = optional_array(hourly, "apparent_temperature")?;
    let is_day = optional_array(hourly, "is_day")?;
    let precip = optional_array(hourly, "precipitation")?;
    let wind = optional_array(hourly, "wind_speed_10m")?;
    let wind_dir = optional_array(hourly, "wind_direction_10m")?;
    let gusts = optional_array(hourly, "wind_gusts_10m")?;
    let uv = optional_array(hourly, "uv_index")?;
    let humidity = optional_array(hourly, "relative_humidity_2m")?;
    let cloud = optional_array(hourly, "cloud_cover")?;
    let mut lengths = vec![times, temps, codes];
    lengths.extend(
        [
            probabilities,
            feels,
            is_day,
            precip,
            wind,
            wind_dir,
            gusts,
            uv,
            humidity,
            cloud,
        ]
        .into_iter()
        .flatten(),
    );
    let length = same_length(&lengths)?;
    // Start at the current local hour (ISO strings sort chronologically).
    let from = match current_time.and_then(|time| time.get(..13)) {
        Some(hour) => {
            let key = format!("{hour}:00");
            times
                .iter()
                .position(|time| time.as_str().is_some_and(|time| time >= key.as_str()))
                .ok_or(WeatherError::BadResponse)?
        }
        None => 0,
    };
    let to = (from + HOURLY_POINTS).min(length);
    (from..to)
        .map(|index| {
            let temp_c = entry_number(&temps[index], TEMP_RANGE.0, TEMP_RANGE.1)?
                .ok_or(WeatherError::BadResponse)?;
            let wind_kmh = optional_at(wind, index, 0.0, 500.0)?.unwrap_or(0.0);
            Ok(HourlyPoint {
                time: time_text(&times[index])?,
                temp_c,
                weather_code: entry_number(&codes[index], 0.0, 999.0)?
                    .ok_or(WeatherError::BadResponse)? as u32,
                precip_prob: optional_at(probabilities, index, 0.0, 100.0)?.unwrap_or(0.0) as u32,
                feels_c: optional_at(feels, index, -200.0, 120.0)?.unwrap_or(temp_c),
                is_day: optional_at(is_day, index, 0.0, 1.0)?.is_none_or(|flag| flag != 0.0),
                precip_mm: optional_at(precip, index, 0.0, 500.0)?.unwrap_or(0.0),
                wind_kmh,
                gust_kmh: optional_at(gusts, index, 0.0, 600.0)?.unwrap_or(wind_kmh),
                wind_dir_deg: optional_at(wind_dir, index, 0.0, 360.0)?.unwrap_or(0.0),
                uv: optional_at(uv, index, 0.0, 30.0)?.unwrap_or(0.0),
                humidity: optional_at(humidity, index, 0.0, 100.0)?,
                cloud: optional_at(cloud, index, 0.0, 100.0)?,
                aqi: None,
            })
        })
        .collect()
}

fn parse_minutely(root: &Map<String, Value>) -> Result<Vec<MinutelyPoint>, WeatherError> {
    let minutely = match root.get("minutely_15") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(object)) => object,
        Some(_) => return Err(WeatherError::BadResponse),
    };
    let times = array(minutely, "time")?;
    let amounts = array(minutely, "precipitation")?;
    let length = same_length(&[times, amounts])?.min(MINUTELY_POINTS);
    (0..length)
        .map(|index| {
            Ok(MinutelyPoint {
                time: time_text(&times[index])?,
                precip_mm: entry_number(&amounts[index], 0.0, 500.0)?.unwrap_or(0.0),
            })
        })
        .collect()
}

fn parse_daily(daily: &Map<String, Value>) -> Result<Vec<DailyPoint>, WeatherError> {
    let dates = array(daily, "time")?;
    let codes = array(daily, "weather_code")?;
    let max = array(daily, "temperature_2m_max")?;
    let min = array(daily, "temperature_2m_min")?;
    let sunrise = array(daily, "sunrise")?;
    let sunset = array(daily, "sunset")?;
    let chance = optional_array(daily, "precipitation_probability_max")?;
    let mut lengths = vec![dates, codes, max, min, sunrise, sunset];
    lengths.extend(chance);
    let length = same_length(&lengths)?.min(DAILY_POINTS);
    let sun = |value: &Value| match value {
        Value::Null => Ok(String::new()),
        other => time_text(other),
    };
    (0..length)
        .map(|index| {
            Ok(DailyPoint {
                date: time_text(&dates[index])?,
                weather_code: entry_number(&codes[index], 0.0, 999.0)?
                    .ok_or(WeatherError::BadResponse)? as u32,
                min_c: entry_number(&min[index], TEMP_RANGE.0, TEMP_RANGE.1)?
                    .ok_or(WeatherError::BadResponse)?,
                max_c: entry_number(&max[index], TEMP_RANGE.0, TEMP_RANGE.1)?
                    .ok_or(WeatherError::BadResponse)?,
                sunrise: sun(&sunrise[index])?,
                sunset: sun(&sunset[index])?,
                precip_prob_max: optional_at(chance, index, 0.0, 100.0)?.map(|value| value as u32),
            })
        })
        .collect()
}

/// Re-shapes a provider forecast. `aqi` stays `None` here; the caller fills it from the air-quality answer.
pub(crate) fn parse_forecast(body: &[u8], now_ms: i64) -> Result<WeatherForecast, WeatherError> {
    let root = parse_object(body)?;
    let timezone = root
        .get("timezone")
        .and_then(Value::as_str)
        .map(clean_text)
        .filter(|timezone| !timezone.is_empty())
        .ok_or(WeatherError::BadResponse)?;
    let utc_offset_seconds = root
        .get("utc_offset_seconds")
        .and_then(Value::as_i64)
        .filter(|offset| offset.abs() <= 86_400)
        .and_then(|offset| i32::try_from(offset).ok())
        .ok_or(WeatherError::BadResponse)?;
    let current = block(&root, "current")?;
    let current_time = current.get("time").and_then(Value::as_str);
    Ok(WeatherForecast {
        fetched_at_ms: now_ms,
        timezone,
        utc_offset_seconds,
        current: parse_current(current)?,
        hourly: parse_hourly(block(&root, "hourly")?, current_time)?,
        minutely: parse_minutely(&root)?,
        daily: parse_daily(block(&root, "daily")?)?,
        aqi: None,
    })
}

/// The air-quality answer: the current US AQI and the hourly series keyed by local ISO time.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AirQuality {
    pub current: Option<u16>,
    pub hourly: Vec<(String, Option<u16>)>,
}

fn aqi_value(value: &Value) -> Option<u16> {
    let number = value
        .as_f64()
        .filter(|n| n.is_finite() && (0.0..=500.0).contains(n))?;
    Some(number.round() as u16)
}

/// The US AQI answer. Anything unusable is empty or `None`: air quality never fails a forecast.
pub(crate) fn parse_air_quality(body: &[u8]) -> AirQuality {
    let Ok(root) = parse_object(body) else {
        return AirQuality::default();
    };
    let current = root
        .get("current")
        .and_then(|current| current.get("us_aqi"))
        .and_then(aqi_value);
    let hourly = root
        .get("hourly")
        .and_then(Value::as_object)
        .and_then(|hourly| {
            let times = hourly.get("time")?.as_array()?;
            let values = hourly.get("us_aqi")?.as_array()?;
            (times.len() == values.len() && times.len() <= MAX_AIR_HOURS).then(|| {
                times
                    .iter()
                    .zip(values)
                    .filter_map(|(time, value)| Some((time_text(time).ok()?, aqi_value(value))))
                    .collect()
            })
        })
        .unwrap_or_default();
    AirQuality { current, hourly }
}

/// Fills each hour's `aqi` from the air-quality series by exact local-time match; no match leaves `None`. Local times
/// repeat at a DST fall-back, so when both series start at the same time an hour is matched by its offset index
/// (when that entry has the same time); anything else falls back to the first entry with the same time.
pub(crate) fn join_hourly_aqi(hourly: &mut [HourlyPoint], air: &AirQuality) {
    let aligned = matches!(
        (hourly.first(), air.hourly.first()),
        (Some(point), Some((time, _))) if *time == point.time
    );
    for (index, point) in hourly.iter_mut().enumerate() {
        let entry = aligned
            .then(|| air.hourly.get(index))
            .flatten()
            .filter(|(time, _)| *time == point.time)
            .or_else(|| air.hourly.iter().find(|(time, _)| *time == point.time));
        point.aqi = entry.and_then(|(_, aqi)| *aqi);
    }
}

// ---- network ----------------------------------------------------------------------------------

pub(crate) fn client() -> Result<&'static reqwest::Client, WeatherError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .https_only(true)
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        // A redirect may only stay on the original host, over https, with no credentials.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            let same_host = attempt
                .previous()
                .first()
                .is_some_and(|first| first.host_str() == url.host_str());
            if attempt.previous().len() >= MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && same_host
            {
                attempt.follow()
            } else {
                attempt.error("redirect leaves the weather host")
            }
        }))
        .build()
        .map_err(|_| WeatherError::Offline)?;
    Ok(CLIENT.get_or_init(|| built))
}

/// The error kind of a failed request. The URL carries the query or coordinates, so it is dropped first.
pub(crate) fn map_request_error(error: reqwest::Error) -> WeatherError {
    let error = error.without_url();
    if error.is_timeout() {
        WeatherError::Timeout
    } else if error.is_connect() {
        WeatherError::Offline
    } else {
        WeatherError::BadResponse
    }
}

async fn fetch(url: &str) -> Result<Vec<u8>, WeatherError> {
    let mut response = client()?.get(url).send().await.map_err(map_request_error)?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(WeatherError::BadResponse);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_RESPONSE_BYTES {
            return Err(WeatherError::BadResponse);
        }
    }
    Ok(body)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

// ---- state write ------------------------------------------------------------------------------

/// What `save_weather_state` does inside the blocking lane: validates and writes only the `weather` section.
/// `Some(revision)` is a compare-and-swap (a lost race is `stale`); `None` overwrites, retrying a few lost races.
/// Returns the section revision after the write.
pub(crate) fn apply_weather_state(
    store: &crate::ui_state::UiStateStore,
    value: Value,
    expected_revision: Option<u32>,
) -> Result<u32, IpcError> {
    use crate::ui_state::{SaveUiStateRequest, UiStateSectionName};
    let section = UiStateSectionName::Weather;
    let mut attempts = if expected_revision.is_some() { 1 } else { 3 };
    loop {
        let expected = match expected_revision {
            Some(revision) => revision,
            None => store.section_revision(section)?,
        };
        let request = SaveUiStateRequest {
            section,
            expected_revision: expected,
            value: value.clone(),
        };
        match store.save(request) {
            Ok(snapshot) => return Ok(snapshot.weather.revision),
            Err(error) if error.code == IpcErrorCode::Stale && attempts > 1 => attempts -= 1,
            Err(error) => return Err(error),
        }
    }
}

// ---- commands ---------------------------------------------------------------------------------

/// Searches cities by name. Island panel only; the query goes to the geocoding host and is never kept.
#[tauri::command]
#[specta::specta]
pub async fn weather_search_cities(
    window: WebviewWindow,
    app: AppHandle,
    query: String,
) -> Result<Vec<WeatherCity>, IpcError> {
    crate::ipc::policy::authorize(&window, "weather_search_cities")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    let query = validate_query(&query)?;
    let body = fetch(&geocode_url(&query)).await?;
    Ok(parse_geocoding(&body)?)
}

/// Fetches the forecast for coordinates. Island panel only; air quality is best effort.
#[tauri::command]
#[specta::specta]
pub async fn weather_forecast(
    window: WebviewWindow,
    app: AppHandle,
    latitude: f64,
    longitude: f64,
) -> Result<WeatherForecast, IpcError> {
    crate::ipc::policy::authorize(&window, "weather_forecast")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    validate_coordinates(latitude, longitude)?;
    Ok(fetch_forecast(latitude, longitude).await?)
}

/// The forecast and the air quality are requested together; a failed air-quality answer only leaves `aqi` empty.
async fn fetch_forecast(latitude: f64, longitude: f64) -> Result<WeatherForecast, WeatherError> {
    let forecast_address = forecast_url(latitude, longitude);
    let air_address = air_quality_url(latitude, longitude);
    let (forecast, air) = tokio::join!(fetch(&forecast_address), fetch(&air_address));
    let mut forecast = parse_forecast(&forecast?, now_ms())?;
    let air = air.map(|body| parse_air_quality(&body)).unwrap_or_default();
    forecast.aqi = air.current;
    join_hourly_aqi(&mut forecast.hourly, &air);
    Ok(forecast)
}

/// Current conditions only (no air quality): the island pill glance. Same fixed host, client and parser as the panel.
pub(crate) async fn fetch_current(
    latitude: f64,
    longitude: f64,
) -> Result<WeatherForecast, WeatherError> {
    validate_coordinates(latitude, longitude)?;
    parse_forecast(&fetch(&forecast_url(latitude, longitude)).await?, now_ms())
}

/// Sets which island page the pill and the panel are on: writes ONLY `lastTab` of the `weather` section (a fresh
/// default state when the section is absent). Top bar only; the bar has no generic UI-state or weather writer.
#[tauri::command]
#[specta::specta]
pub async fn set_island_page(
    window: WebviewWindow,
    app_handle: AppHandle,
    page: WeatherTab,
) -> Result<u32, IpcError> {
    crate::ipc::policy::authorize(&window, "set_island_page")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)
        .map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    let notifier = app_handle.clone();
    let (revision, changed) =
        crate::ipc::blocking::run_blocking_ipc("set_island_page", move || {
            let _admission = admission;
            use crate::ui_state::{SaveUiStateRequest, UiStateSectionName};
            let store = crate::ui_state::store_for_app(&app_handle)?;
            let section = UiStateSectionName::Weather;
            let mut attempts = 3;
            loop {
                let current = store.section(section)?;
                let mut state = match &current.value {
                    Some(value) => {
                        serde_json::from_value::<WeatherState>(value.clone()).map_err(|_| {
                            IpcError::invalid("The saved weather settings are not readable")
                        })?
                    }
                    None => WeatherState::default(),
                };
                if state.last_tab == page {
                    return Ok((current.revision, false));
                }
                state.last_tab = page;
                let value = serde_json::to_value(&state)
                    .map_err(|_| IpcError::invalid("The weather settings could not be read"))?;
                let request = SaveUiStateRequest {
                    section,
                    expected_revision: current.revision,
                    value,
                };
                match store.save(request) {
                    Ok(snapshot) => return Ok((snapshot.weather.revision, true)),
                    Err(error) if error.code == IpcErrorCode::Stale && attempts > 1 => {
                        attempts -= 1
                    }
                    Err(error) => return Err(error),
                }
            }
        })
        .await?;
    if changed {
        crate::ui_state::notify_changed(&notifier);
    }
    Ok(revision)
}

/// Saves the island weather state (cities, units, last tab) to the `weather` UI-state section only.
#[tauri::command]
#[specta::specta]
pub async fn save_weather_state(
    window: WebviewWindow,
    app_handle: AppHandle,
    value: WeatherState,
    expected_revision: Option<u32>,
) -> Result<u32, IpcError> {
    crate::ipc::policy::authorize(&window, "save_weather_state")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)
        .map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    let value = serde_json::to_value(&value)
        .map_err(|_| IpcError::invalid("The weather settings could not be read"))?;
    let notifier = app_handle.clone();
    let (revision, changed) =
        crate::ipc::blocking::run_blocking_ipc("save_weather_state", move || {
            let _admission = admission;
            let store = crate::ui_state::store_for_app(&app_handle)?;
            let section = crate::ui_state::UiStateSectionName::Weather;
            let before = store.section_revision(section)?;
            let revision = apply_weather_state(store, value, expected_revision)?;
            Ok((revision, revision != before))
        })
        .await?;
    if changed {
        crate::ui_state::notify_changed(&notifier);
    }
    Ok(revision)
}

#[cfg(test)]
#[path = "weather_tests.rs"]
mod tests;
