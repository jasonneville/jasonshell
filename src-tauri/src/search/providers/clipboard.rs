//! Clipboard history as search rows. Rows carry a single-line preview and an opaque entry id: the full
//! text stays in [`ClipboardHistory`] and is resolved by id only when a copy or paste action runs.

use super::applied_timing;
use crate::clipboard_history::ClipboardHistory;
use crate::search::contracts::{
    iso_now, SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState,
    SearchProviderId, SearchProviderTiming, SearchResult, SearchResultAction, SearchResultKind,
};
use std::time::Instant;

pub(crate) const CLIPBOARD_PREFIX: &str = "clip ";
pub(crate) const CLIPBOARD_MATCH_REASON: &str = "clipboard";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClipboardSearchInput {
    /// `search.clipboardHistory`.
    pub enabled: bool,
    /// The Clipboard scope is picked in the panel: search without the `clip ` prefix.
    pub scope_clipboard: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ClipboardSearchRun {
    pub results: Vec<SearchResult>,
    pub timing: SearchProviderTiming,
    pub health: SearchProviderHealth,
}

/// The text that filters history, or `None` when this query is not a clipboard query at all.
fn filter_for(query: &str, scope_clipboard: bool) -> Option<String> {
    let lowered_prefix = query.get(..CLIPBOARD_PREFIX.len());
    if lowered_prefix.is_some_and(|prefix| prefix.eq_ignore_ascii_case(CLIPBOARD_PREFIX)) {
        return Some(query[CLIPBOARD_PREFIX.len()..].trim().to_string());
    }
    scope_clipboard.then(|| query.trim().to_string())
}

pub(crate) fn search_clipboard(
    query: &str,
    limit: usize,
    input: &ClipboardSearchInput,
    history: &ClipboardHistory,
) -> ClipboardSearchRun {
    let started_at = iso_now();
    let started = Instant::now();
    if !input.enabled {
        return ClipboardSearchRun {
            results: Vec::new(),
            timing: applied_timing(
                SearchProviderId::Clipboard,
                started,
                started_at,
                SearchProviderCacheState::Disabled,
                0,
            ),
            health: SearchProviderHealth {
                provider_id: SearchProviderId::Clipboard,
                state: SearchProviderHealthState::Disabled,
                reason_code: None,
                message: Some("Clipboard history is off".to_string()),
            },
        };
    }
    let results: Vec<SearchResult> = filter_for(query, input.scope_clipboard)
        .map(|filter| history.search(&filter, limit))
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let id = format!("clipboard:{}", entry.id);
            SearchResult {
                record_key: id.clone(),
                id,
                provider_id: SearchProviderId::Clipboard,
                kind: SearchResultKind::Clipboard,
                title: entry.preview,
                subtitle: Some("Clipboard".to_string()),
                path: None,
                action: SearchResultAction::ClipboardEntry { entry_id: entry.id },
                terms: Vec::new(),
                aliases: Vec::new(),
                score: 0,
                // Keeps newest-first through ranking: the provider, not the text matcher, orders these.
                provider_signal: i32::try_from(limit.saturating_sub(index)).unwrap_or(i32::MAX),
                match_reason: CLIPBOARD_MATCH_REASON.to_string(),
                title_highlight_data: Vec::new(),
                subtitle_highlight_data: Vec::new(),
                icon_url: None,
                reserve: false,
            }
        })
        .collect();
    let count = results.len();
    ClipboardSearchRun {
        results,
        timing: applied_timing(
            SearchProviderId::Clipboard,
            started,
            started_at,
            SearchProviderCacheState::Hit,
            count,
        ),
        health: SearchProviderHealth {
            provider_id: SearchProviderId::Clipboard,
            state: SearchProviderHealthState::Ready,
            reason_code: None,
            message: None,
        },
    }
}
