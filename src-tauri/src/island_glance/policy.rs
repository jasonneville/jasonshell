//! Pure island glance policy: which city the pill shows, whether a cached reading is still fresh, and the payload
//! built from the weather section plus the cache. `std` only (included by path in `tests/island_glance_policy.rs`);
//! `island_glance.rs` converts the real weather types into these plain mirrors.

// Included by path in test binaries that exercise only part of the API.
#![allow(dead_code)]

/// The News glance is a headline of at most this many characters and an outlet name of at most the second constant.
pub const GLANCE_NEWS_HEADLINE_MAX_CHARS: usize = 120;
pub const GLANCE_NEWS_OUTLET_MAX_CHARS: usize = 40;

/// A cached reading older than this (or exactly this old) is never shown.
pub const GLANCE_MAX_AGE_MS: i64 = 3_600_000;

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherCity {
    pub id: String,
    pub name: String,
}

/// The parts of the saved weather section the glance needs. `units`: auto | metric | imperial; `last_tab`: media |
/// weather | news.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherState {
    pub cities: Vec<WeatherCity>,
    pub default_city_id: Option<String>,
    pub active_city_id: Option<String>,
    pub units: String,
    pub last_tab: String,
}

/// One current-conditions reading for a city.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherGlance {
    pub city_id: String,
    pub city_name: String,
    pub temp_c: f64,
    pub weather_code: i32,
    pub is_day: bool,
    pub fetched_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IslandGlance {
    pub page: String,
    pub units: String,
    pub has_city: bool,
    pub weather: Option<WeatherGlance>,
}

/// `activeCityId ?? defaultCityId ?? cities[0]`; an id that matches no saved city falls through to the next rule.
pub fn choose_city(state: &WeatherState) -> Option<&WeatherCity> {
    let saved = |id: &Option<String>| {
        id.as_deref()
            .and_then(|id| state.cities.iter().find(|city| city.id == id))
    };
    saved(&state.active_city_id)
        .or_else(|| saved(&state.default_city_id))
        .or_else(|| state.cities.first())
}

/// Strictly younger than [`GLANCE_MAX_AGE_MS`]. A reading from the future (clock skew) counts as fresh and never
/// panics.
pub fn glance_is_fresh(fetched_at_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(fetched_at_ms) < GLANCE_MAX_AGE_MS
}

/// The payload: page and units mirror the saved section; the reading is served only when it belongs to the chosen
/// city and is fresh.
pub fn build_glance(
    state: &WeatherState,
    cached: Option<&WeatherGlance>,
    now_ms: i64,
) -> IslandGlance {
    let chosen = choose_city(state);
    let weather = chosen.and_then(|city| {
        cached
            .filter(|glance| {
                glance.city_id == city.id && glance_is_fresh(glance.fetched_at_ms, now_ms)
            })
            .cloned()
    });
    IslandGlance {
        page: state.last_tab.clone(),
        units: state.units.clone(),
        has_city: !state.cities.is_empty(),
        weather,
    }
}

/// Whether the refresher fetches now. Only a chosen city can be fetched; a fetch is due when that city is not the one
/// last attempted (a new choice) or the due time has come (the 15 minute cadence, or the retry after a failure).
/// A missing cache never triggers a fetch by itself, so an offline moment cannot turn every wake into a request.
pub fn should_fetch(
    chosen_city_id: Option<&str>,
    last_attempted_city_id: Option<&str>,
    now_ms: i64,
    due_ms: i64,
) -> bool {
    match chosen_city_id {
        None => false,
        Some(chosen) => last_attempted_city_id != Some(chosen) || now_ms >= due_ms,
    }
}

/// One top-story candidate of the news cache, as plain strings (topic and outlet are their ids).
#[derive(Debug, Clone, PartialEq)]
pub struct NewsCandidate {
    pub headline: String,
    pub outlet_id: String,
    pub outlet_name: String,
    pub topic: String,
}

/// The headline and outlet the pill shows on its News page.
#[derive(Debug, Clone, PartialEq)]
pub struct NewsGlance {
    pub headline: String,
    pub outlet: String,
}

/// Control characters become spaces, whitespace collapses, the text is trimmed and cut to `max_chars` characters (an
/// ellipsis replaces the last one when cut). Empty text is `None`.
pub fn clamp_glance_text(text: &str, max_chars: usize) -> Option<String> {
    let mut collapsed = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            pending_space = !collapsed.is_empty();
            continue;
        }
        if pending_space {
            collapsed.push(' ');
            pending_space = false;
        }
        collapsed.push(ch);
    }
    if collapsed.is_empty() || max_chars == 0 {
        return None;
    }
    if collapsed.chars().count() <= max_chars {
        return Some(collapsed);
    }
    let mut cut: String = collapsed.chars().take(max_chars - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('\u{2026}');
    Some(cut)
}

/// The first candidate whose outlet is not hidden and whose topic is not muted, clamped to the payload limits
/// (headline 120 characters, outlet 40). `None` when nothing qualifies.
pub fn pick_news_glance(
    candidates: &[NewsCandidate],
    hidden_outlets: &[String],
    muted_topics: &[String],
) -> Option<NewsGlance> {
    candidates
        .iter()
        .find(|candidate| {
            !hidden_outlets.contains(&candidate.outlet_id)
                && !muted_topics.contains(&candidate.topic)
        })
        .and_then(|candidate| {
            Some(NewsGlance {
                headline: clamp_glance_text(&candidate.headline, GLANCE_NEWS_HEADLINE_MAX_CHARS)?,
                outlet: clamp_glance_text(&candidate.outlet_name, GLANCE_NEWS_OUTLET_MAX_CHARS)?,
            })
        })
}
