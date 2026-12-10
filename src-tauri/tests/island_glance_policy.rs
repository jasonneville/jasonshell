//! Island glance pure policy (RED until `src-tauri/src/island_glance/policy.rs` exists).
//!
//! # Seam the production code must provide
//!
//! `src/island_glance/policy.rs` is `std` only (no `crate::`, no serde, no tauri), so this test includes it by path
//! (same pattern as `island_panel_placement.rs`). `island_glance.rs` declares `mod policy;` and converts the real
//! `WeatherState` / forecast into these plain mirror types. Required API, all `pub`, all `Debug + Clone + PartialEq`:
//!
//! * `struct WeatherCity { pub id: String, pub name: String }`
//! * `struct WeatherState { pub cities: Vec<WeatherCity>, pub default_city_id: Option<String>,
//!   pub active_city_id: Option<String>, pub units: String, pub last_tab: String }`
//!   (`units`: "auto" | "metric" | "imperial"; `last_tab`: "media" | "weather")
//! * `struct WeatherGlance { pub city_id: String, pub city_name: String, pub temp_c: f64, pub weather_code: i32,
//!   pub is_day: bool, pub fetched_at_ms: i64 }`
//! * `struct IslandGlance { pub page: String, pub units: String, pub has_city: bool, pub weather: Option<WeatherGlance> }`
//! * `const GLANCE_MAX_AGE_MS: i64 = 3_600_000`
//! * `fn choose_city(state: &WeatherState) -> Option<&WeatherCity>`: `activeCityId ?? defaultCityId ?? cities[0]`;
//!   an id that matches no saved city falls through to the next rule; an empty list is `None`.
//! * `fn glance_is_fresh(fetched_at_ms: i64, now_ms: i64) -> bool`: `now - fetched < 3_600_000` (strict). A fetch time in
//!   the future (clock skew) never panics.
//! * `fn should_fetch(chosen_city_id: Option<&str>, last_attempted_city_id: Option<&str>, now_ms: i64, due_ms: i64) -> bool`
//!   (no chosen city -> false; a different city than last attempted -> true regardless of due; same city -> now >= due)
//! * `fn build_glance(state: &WeatherState, cached: Option<&WeatherGlance>, now_ms: i64) -> IslandGlance`:
//!   `page`/`units` mirror `last_tab`/`units`, `has_city` = cities non-empty; `weather` = the cache only when it is for
//!   the CHOSEN city and fresh, else `None`; no city -> `None` whatever the cache holds.
use std::path::PathBuf;

#[path = "../src/island_glance/policy.rs"]
mod policy;

use policy::{
    build_glance, choose_city, clamp_glance_text, glance_is_fresh, pick_news_glance, should_fetch,
    IslandGlance, NewsCandidate, WeatherCity, WeatherGlance, WeatherState, GLANCE_MAX_AGE_MS,
    GLANCE_NEWS_HEADLINE_MAX_CHARS, GLANCE_NEWS_OUTLET_MAX_CHARS,
};

const NOW: i64 = 1_800_000_000_000;

fn city(id: &str) -> WeatherCity {
    WeatherCity {
        id: id.to_string(),
        name: format!("City {id}"),
    }
}

fn state(cities: &[&str], default: Option<&str>, active: Option<&str>) -> WeatherState {
    WeatherState {
        cities: cities.iter().map(|id| city(id)).collect(),
        default_city_id: default.map(str::to_string),
        active_city_id: active.map(str::to_string),
        units: "metric".to_string(),
        last_tab: "media".to_string(),
    }
}

fn glance_for(id: &str, fetched_at_ms: i64) -> WeatherGlance {
    WeatherGlance {
        city_id: id.to_string(),
        city_name: format!("City {id}"),
        temp_c: 18.0,
        weather_code: 3,
        is_day: true,
        fetched_at_ms,
    }
}

#[allow(dead_code)]
fn _anchor() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// ---- city choice -----------------------------------------------------------------------------------------------

#[test]
fn the_active_city_wins() {
    let s = state(&["a", "b", "c"], Some("b"), Some("c"));
    assert_eq!(choose_city(&s).map(|c| c.id.as_str()), Some("c"));
}

#[test]
fn the_default_city_is_next() {
    let s = state(&["a", "b", "c"], Some("b"), None);
    assert_eq!(choose_city(&s).map(|c| c.id.as_str()), Some("b"));
}

#[test]
fn the_first_saved_city_is_the_last_resort() {
    let s = state(&["a", "b"], None, None);
    assert_eq!(choose_city(&s).map(|c| c.id.as_str()), Some("a"));
}

#[test]
fn a_dangling_active_or_default_id_falls_through() {
    assert_eq!(
        choose_city(&state(&["a", "b"], Some("b"), Some("gone"))).map(|c| c.id.as_str()),
        Some("b")
    );
    assert_eq!(
        choose_city(&state(&["a", "b"], Some("gone"), Some("gone-too"))).map(|c| c.id.as_str()),
        Some("a")
    );
}

#[test]
fn no_cities_means_no_choice_even_with_ids_set() {
    assert!(choose_city(&state(&[], Some("a"), Some("a"))).is_none());
    assert!(choose_city(&state(&[], None, None)).is_none());
}

// ---- staleness -------------------------------------------------------------------------------------------------

#[test]
fn a_glance_is_fresh_strictly_under_one_hour() {
    assert_eq!(GLANCE_MAX_AGE_MS, 3_600_000);
    assert!(glance_is_fresh(NOW, NOW));
    assert!(glance_is_fresh(NOW - 3_599_999, NOW));
    assert!(
        !glance_is_fresh(NOW - 3_600_000, NOW),
        "exactly one hour is stale"
    );
    assert!(!glance_is_fresh(NOW - 3_600_001, NOW));
    assert!(!glance_is_fresh(0, NOW));
}

#[test]
fn clock_skew_never_panics() {
    let _ = glance_is_fresh(NOW + 5_000, NOW);
    let _ = glance_is_fresh(i64::MAX, i64::MIN);
    let _ = glance_is_fresh(i64::MIN, i64::MAX);
}

// ---- payload build ---------------------------------------------------------------------------------------------

#[test]
fn the_payload_mirrors_page_units_and_has_city() {
    let mut s = state(&["a"], None, None);
    s.last_tab = "weather".to_string();
    s.units = "imperial".to_string();
    let g: IslandGlance = build_glance(&s, None, NOW);
    assert_eq!(g.page, "weather");
    assert_eq!(g.units, "imperial");
    assert!(g.has_city);
    assert!(g.weather.is_none(), "no cache, no weather");
}

#[test]
fn a_fresh_cache_for_the_chosen_city_is_served() {
    let s = state(&["a", "b"], Some("b"), None);
    let cached = glance_for("b", NOW - 60_000);
    let g = build_glance(&s, Some(&cached), NOW);
    assert_eq!(g.weather.as_ref(), Some(&cached));
}

#[test]
fn a_stale_cache_is_dropped() {
    let s = state(&["a"], None, None);
    let cached = glance_for("a", NOW - GLANCE_MAX_AGE_MS);
    assert!(build_glance(&s, Some(&cached), NOW).weather.is_none());
}

#[test]
fn a_cache_for_another_city_is_never_shown() {
    let s = state(&["a", "b"], None, Some("b"));
    let cached = glance_for("a", NOW - 1_000);
    assert!(build_glance(&s, Some(&cached), NOW).weather.is_none());
}

#[test]
fn no_city_means_no_weather_and_has_city_false_even_with_a_cache() {
    let s = state(&[], None, None);
    let cached = glance_for("a", NOW);
    let g = build_glance(&s, Some(&cached), NOW);
    assert!(!g.has_city);
    assert!(g.weather.is_none());
}

#[test]
fn changing_the_chosen_city_invalidates_the_previous_glance() {
    let mut s = state(&["a", "b"], None, Some("a"));
    let cached = glance_for("a", NOW - 1_000);
    assert!(build_glance(&s, Some(&cached), NOW).weather.is_some());
    s.active_city_id = Some("b".to_string());
    assert!(build_glance(&s, Some(&cached), NOW).weather.is_none());
}

#[test]
fn the_build_is_pure_and_repeatable() {
    let s = state(&["a"], None, None);
    let cached = glance_for("a", NOW - 5);
    assert_eq!(
        build_glance(&s, Some(&cached), NOW),
        build_glance(&s, Some(&cached), NOW)
    );
}

// ---- fetch scheduling ------------------------------------------------------------------------------------------

#[test]
fn no_chosen_city_never_fetches() {
    assert!(!should_fetch(None, None, NOW, 0));
    assert!(!should_fetch(None, Some("a"), NOW, 0));
    assert!(!should_fetch(None, Some("a"), NOW, NOW + 1));
}

#[test]
fn a_city_change_fetches_regardless_of_the_due_time() {
    assert!(should_fetch(Some("b"), Some("a"), NOW, NOW + 900_000));
    assert!(should_fetch(Some("b"), Some("a"), NOW, i64::MAX));
}

#[test]
fn the_same_city_waits_for_the_due_time_even_after_a_failed_fetch() {
    assert!(!should_fetch(Some("a"), Some("a"), NOW, NOW + 1));
    assert!(!should_fetch(Some("a"), Some("a"), NOW - 1, NOW));
}

#[test]
fn the_same_city_fetches_at_and_after_the_due_time() {
    assert!(should_fetch(Some("a"), Some("a"), NOW, NOW));
    assert!(should_fetch(Some("a"), Some("a"), NOW + 1, NOW));
}

#[test]
fn the_first_attempt_for_a_chosen_city_fetches() {
    assert!(should_fetch(Some("a"), None, NOW, NOW + 900_000));
}

#[test]
fn extreme_values_never_panic() {
    for (now, due) in [
        (i64::MIN, i64::MAX),
        (i64::MAX, i64::MIN),
        (0, 0),
        (i64::MAX, i64::MAX),
    ] {
        let _ = should_fetch(Some("a"), Some("a"), now, due);
        let _ = should_fetch(Some("a"), None, now, due);
        let _ = should_fetch(None, None, now, due);
    }
}

// ---- news glance -----------------------------------------------------------------------------------------------

fn candidate(headline: &str, outlet_id: &str, topic: &str) -> NewsCandidate {
    NewsCandidate {
        headline: headline.to_string(),
        outlet_id: outlet_id.to_string(),
        outlet_name: format!("Outlet {outlet_id}"),
        topic: topic.to_string(),
    }
}

#[test]
fn the_news_page_is_a_page_the_glance_mirrors_and_the_news_glance_never_enters_the_weather_build() {
    let mut s = state(&["a"], None, None);
    s.last_tab = "news".to_string();
    let built: IslandGlance = build_glance(&s, None, NOW);
    assert_eq!(built.page, "news");
    assert!(built.weather.is_none());
}

#[test]
fn the_news_glance_is_the_first_candidate_that_is_not_hidden_or_muted() {
    let list = vec![
        candidate("First story", "a", "tech"),
        candidate("Second story", "b", "world"),
        candidate("Third story", "c", "sports"),
    ];
    let pick = |hidden: &[&str], muted: &[&str]| {
        let hidden: Vec<String> = hidden.iter().map(|s| s.to_string()).collect();
        let muted: Vec<String> = muted.iter().map(|s| s.to_string()).collect();
        pick_news_glance(&list, &hidden, &muted).map(|g| g.headline)
    };
    assert_eq!(pick(&[], &[]).as_deref(), Some("First story"));
    assert_eq!(pick(&["a"], &[]).as_deref(), Some("Second story"));
    assert_eq!(pick(&[], &["tech"]).as_deref(), Some("Second story"));
    assert_eq!(pick(&["a"], &["world"]).as_deref(), Some("Third story"));
    assert_eq!(pick(&["a", "b", "c"], &[]), None);
    assert_eq!(pick(&[], &["tech", "world", "sports"]), None);
    assert!(pick_news_glance(&[], &[], &[]).is_none(), "no cache, no glance");
}

#[test]
fn the_news_glance_is_clamped_to_the_payload_limits_and_cleaned() {
    assert_eq!(GLANCE_NEWS_HEADLINE_MAX_CHARS, 120);
    assert_eq!(GLANCE_NEWS_OUTLET_MAX_CHARS, 40);
    let long = candidate(&"w".repeat(500), "a", "tech");
    let glance = pick_news_glance(&[long], &[], &[]).unwrap();
    assert_eq!(glance.headline.chars().count(), 120);
    assert!(glance.headline.ends_with('\u{2026}'));
    let mut named = candidate("Short", "a", "tech");
    named.outlet_name = "N".repeat(100);
    let glance = pick_news_glance(&[named], &[], &[]).unwrap();
    assert_eq!(glance.outlet.chars().count(), 40);
    assert_eq!(clamp_glance_text("  a \n\t b\u{0}c  ", 50).as_deref(), Some("a b c"));
    assert_eq!(clamp_glance_text("exactly10!", 10).as_deref(), Some("exactly10!"));
    assert_eq!(clamp_glance_text("", 10), None);
    assert_eq!(clamp_glance_text(" \n ", 10), None);
    assert_eq!(clamp_glance_text("abc", 0), None);
    assert_eq!(clamp_glance_text(&"\u{e9}".repeat(300), 120).unwrap().chars().count(), 120);
    // An empty headline or outlet name yields no glance rather than an empty pill.
    assert!(pick_news_glance(&[candidate("   ", "a", "tech")], &[], &[]).is_none());
}
