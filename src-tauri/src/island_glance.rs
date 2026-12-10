//! The `island-glance` feed topic: what the top-bar island pill shows for its pages (the current page, the units and
//! the weather glance), served to the top bar and the island panel.
//!
//! `page`, `units` and `hasCity` mirror the saved `weather` UI-state section; every weather-section change wakes the
//! refresher, which re-notifies the topic. The weather reading comes from the same Open-Meteo forecast path as the
//! panel (`weather::fetch_current`, current conditions only) for the chosen city, on the first subscriber, every 15
//! minutes while subscribed, and when the chosen city changes. With no city there is no weather and no network. A
//! failed fetch keeps the last reading for the same city until it is an hour old.
//!
//! `news` is the top story of the last fetched News feed (`news::glance_candidates`, filtered by the saved hidden outlets
//! and muted topics), `None` without a feed. The glance never fetches news: a feed build calls `news_changed`, which only
//! re-notifies the topic.
//!
//! Privacy: the refresher exists only between the first subscriber and the last unsubscribe (or the exit); the cache
//! dies with it. Nothing here is logged or persisted.

// The policy mirrors carry fields only its own tests read (names, the freshness helper); `policy.rs` allows
// `dead_code` itself (an inner attribute), because test binaries include it by path.
mod policy;

use crate::ipc::IpcError;
use crate::sync_ext::LockExt;
use crate::weather::{self, WeatherTab, WeatherUnits};
use policy::{
    build_glance, choose_city, pick_news_glance, should_fetch, NewsCandidate,
    WeatherCity as PlainCity, WeatherGlance, WeatherState as PlainState,
};
use serde::Serialize;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::AppHandle;

/// How often the weather is refreshed while the topic has a subscriber.
const REFRESH_EVERY: Duration = Duration::from_secs(15 * 60);
/// Retry delay after a failed fetch (the cadence is not lost to one offline moment).
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The topic payload.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IslandGlance {
    pub page: WeatherTab,
    pub units: WeatherUnits,
    pub has_city: bool,
    pub weather: Option<IslandGlanceWeather>,
    /// The top story of the last fetched News feed (never fetched for the glance); `None` without a feed.
    pub news: Option<IslandGlanceNews>,
}

/// The News page's glance: a headline (at most 120 characters) and its outlet (at most 40).
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IslandGlanceNews {
    pub headline: String,
    pub outlet: String,
}

/// One current-conditions reading for the chosen city.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IslandGlanceWeather {
    pub city_name: String,
    pub temp_c: f64,
    pub weather_code: u32,
    pub is_day: bool,
    #[specta(type = f64)]
    pub fetched_at_ms: i64,
}

struct Control {
    /// Bumped on every start and stop; a worker of an older generation ends and stores nothing.
    generation: u64,
    running: bool,
    /// A weather-section change is waiting to be looked at.
    wake: bool,
}

static CONTROL: Mutex<Control> = Mutex::new(Control {
    generation: 0,
    running: false,
    wake: false,
});
static SIGNAL: Condvar = Condvar::new();
static CACHE: Mutex<Option<WeatherGlance>> = Mutex::new(None);
static WORKERS: OnceLock<crate::shutdown_workers::WorkerGroup> = OnceLock::new();

fn plain_units(units: WeatherUnits) -> &'static str {
    match units {
        WeatherUnits::Auto => "auto",
        WeatherUnits::Metric => "metric",
        WeatherUnits::Imperial => "imperial",
    }
}

fn plain_page(page: WeatherTab) -> &'static str {
    match page {
        WeatherTab::Media => "media",
        WeatherTab::Weather => "weather",
        WeatherTab::News => "news",
    }
}

/// The user's hidden outlets and muted topics from the saved `news` section (an absent or unreadable section hides
/// nothing). Only those two lists are read.
fn news_filters(app: &AppHandle) -> (Vec<String>, Vec<String>) {
    #[derive(serde::Deserialize, Default)]
    #[serde(rename_all = "camelCase")]
    struct Filters {
        #[serde(default)]
        hidden_outlets: Vec<String>,
        #[serde(default)]
        muted: Vec<String>,
    }
    let filters = crate::ui_state::store_for_app(app)
        .and_then(|store| store.section(crate::ui_state::UiStateSectionName::News))
        .ok()
        .and_then(|section| section.value)
        .and_then(|value| serde_json::from_value::<Filters>(value).ok())
        .unwrap_or_default();
    (filters.hidden_outlets, filters.muted)
}

fn news_glance(app: &AppHandle) -> Option<IslandGlanceNews> {
    let candidates: Vec<NewsCandidate> = crate::news::glance_candidates()
        .into_iter()
        .map(|candidate| NewsCandidate {
            headline: candidate.headline,
            outlet_id: candidate.outlet_id,
            outlet_name: candidate.outlet_name,
            topic: candidate.topic.to_owned(),
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let (hidden, muted) = news_filters(app);
    pick_news_glance(&candidates, &hidden, &muted).map(|glance| IslandGlanceNews {
        headline: glance.headline,
        outlet: glance.outlet,
    })
}

/// A News feed was built: re-notifies the topic (when anyone listens) so the pill shows the new headline. Never fetches.
pub(crate) fn news_changed(app: &AppHandle) {
    if CONTROL.lock_or_recover().running {
        notify(app);
    }
}

fn plain_state(state: &weather::WeatherState) -> PlainState {
    PlainState {
        cities: state
            .cities
            .iter()
            .map(|city| PlainCity {
                id: city.id.clone(),
                name: city.name.clone(),
            })
            .collect(),
        default_city_id: state.default_city_id.clone(),
        active_city_id: state.active_city_id.clone(),
        units: plain_units(state.units).to_owned(),
        last_tab: plain_page(state.last_tab).to_owned(),
    }
}

/// The saved weather section; an absent or unreadable section is a fresh default.
fn read_weather(app: &AppHandle) -> Result<weather::WeatherState, IpcError> {
    let section = crate::ui_state::store_for_app(app)?
        .section(crate::ui_state::UiStateSectionName::Weather)?;
    let state = section
        .value
        .and_then(|value| serde_json::from_value::<weather::WeatherState>(value).ok())
        .unwrap_or_default();
    Ok(state)
}

fn cached() -> Option<WeatherGlance> {
    CACHE.lock_or_recover().clone()
}

/// The payload for the topic, built at send time from the saved section and the cache.
pub(crate) fn snapshot(app: &AppHandle) -> Result<IslandGlance, IpcError> {
    let state = read_weather(app)?;
    let built = build_glance(&plain_state(&state), cached().as_ref(), weather::now_ms());
    Ok(IslandGlance {
        page: match built.page.as_str() {
            "weather" => WeatherTab::Weather,
            "news" => WeatherTab::News,
            _ => WeatherTab::Media,
        },
        units: match built.units.as_str() {
            "metric" => WeatherUnits::Metric,
            "imperial" => WeatherUnits::Imperial,
            _ => WeatherUnits::Auto,
        },
        has_city: built.has_city,
        weather: built.weather.map(|glance| IslandGlanceWeather {
            city_name: glance.city_name,
            temp_c: glance.temp_c,
            weather_code: u32::try_from(glance.weather_code).unwrap_or(0),
            is_day: glance.is_day,
            fetched_at_ms: glance.fetched_at_ms,
        }),
        news: news_glance(app),
    })
}

fn notify(app: &AppHandle) {
    crate::state_feed::notify(app, crate::state_feed::StateTopic::IslandGlance);
}

fn is_current(generation: u64) -> bool {
    let control = CONTROL.lock_or_recover();
    control.running && control.generation == generation
}

/// A UI-state commit happened: wakes the refresher (if any) so it re-notifies on a weather-section change and
/// fetches for a new chosen city. O(1); no store read here.
pub(crate) fn ui_state_changed(app: &AppHandle) {
    let running = {
        let mut control = CONTROL.lock_or_recover();
        if control.running {
            control.wake = true;
            SIGNAL.notify_all();
        }
        control.running
    };
    // Page and units frames must not wait behind a blocking fetch: notify here, the snapshot is built at send time.
    if running {
        notify(app);
    }
}

/// The first subscriber arrived: starts the refresher unless one runs.
pub(crate) fn start(app: &AppHandle) {
    let generation = {
        let mut control = CONTROL.lock_or_recover();
        if control.running {
            return;
        }
        control.running = true;
        control.generation += 1;
        control.wake = false;
        control.generation
    };
    let worker_app = app.clone();
    let spawned = WORKERS
        .get_or_init(Default::default)
        .spawn_named("jasonshell-island-glance", move || {
            run(&worker_app, generation)
        });
    if spawned.is_err() {
        stop();
    }
}

/// The last subscriber left (or the shell is exiting): ends the refresher and drops the cache.
pub(crate) fn stop() {
    {
        let mut control = CONTROL.lock_or_recover();
        control.running = false;
        control.generation += 1;
        control.wake = false;
        SIGNAL.notify_all();
    }
    *CACHE.lock_or_recover() = None;
}

/// Ends the refresher at the graceful exit.
pub(crate) fn shutdown() {
    stop();
}

/// Waits until `deadline`, a wake or the end of this generation. True while the generation is still current.
fn wait_for_work(generation: u64, deadline: Instant) -> bool {
    let mut control = CONTROL.lock_or_recover();
    loop {
        if !control.running || control.generation != generation {
            return false;
        }
        if control.wake {
            control.wake = false;
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        control = SIGNAL
            .wait_timeout(control, remaining)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

fn run(app: &AppHandle, generation: u64) {
    let clock = Instant::now();
    let elapsed_ms = || i64::try_from(clock.elapsed().as_millis()).unwrap_or(i64::MAX);
    let mut last_attempted: Option<String> = None;
    let mut due = Instant::now();
    let mut due_ms = 0_i64;
    while is_current(generation) && !crate::graceful_exit::is_exit_accepted(app) {
        let Ok(state) = read_weather(app) else {
            if !wait_for_work(generation, Instant::now() + RETRY_AFTER) {
                return;
            }
            continue;
        };
        let plain = plain_state(&state);
        let chosen = choose_city(&plain).map(|city| city.id.clone());
        if should_fetch(
            chosen.as_deref(),
            last_attempted.as_deref(),
            elapsed_ms(),
            due_ms,
        ) {
            if let Some(city_id) = chosen.as_deref() {
                let before = snapshot(app).ok();
                last_attempted = Some(city_id.to_owned());
                let wait = if refresh(app, generation, &state, city_id) {
                    REFRESH_EVERY
                } else {
                    RETRY_AFTER
                };
                due = Instant::now() + wait;
                due_ms = elapsed_ms() + i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
                // Only a changed payload is worth a frame (a failed fetch may still have left a reading stale).
                if snapshot(app).ok() != before {
                    notify(app);
                }
            }
        } else if chosen.is_none() {
            *CACHE.lock_or_recover() = None;
            last_attempted = None;
            due = Instant::now() + REFRESH_EVERY;
        }
        if !wait_for_work(generation, due) {
            return;
        }
    }
}

/// Fetches current conditions for `city_id` and caches them. False when the fetch failed or the generation ended.
fn refresh(app: &AppHandle, generation: u64, state: &weather::WeatherState, city_id: &str) -> bool {
    let Some(city) = state.cities.iter().find(|city| city.id == city_id) else {
        return false;
    };
    let Ok(forecast) =
        tauri::async_runtime::block_on(weather::fetch_current(city.latitude, city.longitude))
    else {
        return false;
    };
    // The generation check and the write share one CONTROL hold, so a concurrent stop() cannot be overtaken.
    let control = CONTROL.lock_or_recover();
    if !control.running
        || control.generation != generation
        || crate::graceful_exit::is_exit_accepted(app)
    {
        return false;
    }
    *CACHE.lock_or_recover() = Some(WeatherGlance {
        city_id: city.id.clone(),
        city_name: city.name.clone(),
        temp_c: forecast.current.temp_c,
        weather_code: i32::try_from(forecast.current.weather_code).unwrap_or(0),
        is_day: forecast.current.is_day,
        fetched_at_ms: forecast.fetched_at_ms,
    });
    true
}
