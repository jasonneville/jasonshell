pub(crate) mod apps;
pub(crate) mod apps_folder;
mod apps_watch;
pub(crate) mod bookmarks;
#[cfg(test)]
mod bookmarks_tier1_tests;
#[cfg(test)]
mod bookmarks_refresh_tests;
pub(crate) mod calculator;
#[cfg(test)]
mod calculator_tier1_tests;
pub(crate) mod clipboard;
#[cfg(test)]
mod clipboard_tier3_tests;
pub(crate) mod everything;
#[cfg(test)]
pub(crate) mod everything_reliability_tests;
pub(crate) mod local;
#[cfg(test)]
mod local_cache_tests;
pub(crate) mod open_windows;
pub(crate) mod plugins;
#[cfg(test)]
mod plugins_tier3_tests;
pub(crate) mod quick_commands;
#[cfg(test)]
mod quick_commands_tier1_tests;
#[cfg(test)]
mod review_tier1_tests;
pub(crate) mod settings;
pub(crate) mod web;
#[cfg(test)]
mod web_tier1_tests;
pub(crate) mod window_actions;
#[cfg(test)]
mod window_actions_tier3_tests;

use crate::search::contracts::{
    iso_now, SearchProviderCacheState, SearchProviderId, SearchProviderTiming,
};
use std::time::Instant;

/// The timing record every in-memory provider reports, applied and fresh.
pub(crate) fn applied_timing(
    provider_id: SearchProviderId,
    started: Instant,
    started_at: String,
    cache: SearchProviderCacheState,
    result_count: usize,
) -> SearchProviderTiming {
    SearchProviderTiming {
        provider_id,
        started_at,
        ended_at: Some(iso_now()),
        duration_ms: started.elapsed().as_secs_f64() * 1000.0,
        cache,
        cache_age_ms: None,
        result_count,
        applied: true,
        discarded_as_stale: false,
    }
}
