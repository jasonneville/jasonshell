//! The `window-actions` provider: type "snap left" to arrange the window that was in front before the
//! search panel opened. Rows only exist while such a window is remembered; the target identity itself is
//! attached by Rust when the rows are registered, never by the renderer.

use super::applied_timing;
use crate::search::contracts::{
    iso_now, SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState,
    SearchProviderId, SearchProviderTiming, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::window_snap::SnapAction;
use std::time::Instant;

pub(crate) const WINDOW_ACTION_MATCH_REASON: &str = "windowAction";
const MIN_QUERY_CHARS: usize = 2;
const EXACT_SCORE: i32 = 100;
const PREFIX_SCORE: i32 = 80;

struct Entry {
    action: SnapAction,
    id: &'static str,
    title: &'static str,
    phrases: &'static [&'static str],
}

const ENTRIES: &[Entry] = &[
    Entry {
        action: SnapAction::Left,
        id: "left",
        title: "Snap left",
        phrases: &["snap left"],
    },
    Entry {
        action: SnapAction::Right,
        id: "right",
        title: "Snap right",
        phrases: &["snap right"],
    },
    Entry {
        action: SnapAction::Top,
        id: "top",
        title: "Snap top",
        phrases: &["snap top"],
    },
    Entry {
        action: SnapAction::Bottom,
        id: "bottom",
        title: "Snap bottom",
        phrases: &["snap bottom"],
    },
    Entry {
        action: SnapAction::TopLeft,
        id: "topLeft",
        title: "Snap top left",
        phrases: &["snap top left"],
    },
    Entry {
        action: SnapAction::TopRight,
        id: "topRight",
        title: "Snap top right",
        phrases: &["snap top right"],
    },
    Entry {
        action: SnapAction::BottomLeft,
        id: "bottomLeft",
        title: "Snap bottom left",
        phrases: &["snap bottom left"],
    },
    Entry {
        action: SnapAction::BottomRight,
        id: "bottomRight",
        title: "Snap bottom right",
        phrases: &["snap bottom right"],
    },
    Entry {
        action: SnapAction::LeftThird,
        id: "leftThird",
        title: "Snap left third",
        phrases: &["snap left third"],
    },
    Entry {
        action: SnapAction::CenterThird,
        id: "centerThird",
        title: "Snap center third",
        phrases: &["snap center third"],
    },
    Entry {
        action: SnapAction::RightThird,
        id: "rightThird",
        title: "Snap right third",
        phrases: &["snap right third"],
    },
    Entry {
        action: SnapAction::LeftTwoThirds,
        id: "leftTwoThirds",
        title: "Snap left two thirds",
        phrases: &["snap left two thirds"],
    },
    Entry {
        action: SnapAction::RightTwoThirds,
        id: "rightTwoThirds",
        title: "Snap right two thirds",
        phrases: &["snap right two thirds"],
    },
    Entry {
        action: SnapAction::Maximize,
        id: "maximize",
        title: "Maximize window",
        phrases: &["maximize", "snap maximize"],
    },
    Entry {
        action: SnapAction::Center,
        id: "center",
        title: "Center window",
        phrases: &["center", "snap center"],
    },
    Entry {
        action: SnapAction::Restore,
        id: "restore",
        title: "Restore window",
        phrases: &["restore", "snap restore"],
    },
];

#[derive(Clone, Debug)]
pub(crate) struct WindowActionsSearchRun {
    pub results: Vec<SearchResult>,
    pub timing: SearchProviderTiming,
    pub health: SearchProviderHealth,
}

/// Lowercase ASCII, single spaces, trimmed.
fn normalize_query(query: &str) -> String {
    query
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Exact phrase beats a phrase that merely starts with the query.
fn match_score(entry: &Entry, query: &str) -> Option<i32> {
    entry
        .phrases
        .iter()
        .filter_map(|phrase| {
            if *phrase == query {
                Some(EXACT_SCORE)
            } else {
                phrase.starts_with(query).then_some(PREFIX_SCORE)
            }
        })
        .max()
}

fn matching_entries(query: &str) -> Vec<(&'static Entry, i32)> {
    let query = normalize_query(query);
    if query.chars().count() < MIN_QUERY_CHARS {
        return Vec::new();
    }
    let mut matches: Vec<(&'static Entry, i32)> = ENTRIES
        .iter()
        .filter_map(|entry| match_score(entry, &query).map(|score| (entry, score)))
        .collect();
    matches.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    matches
}

fn row(entry: &Entry, score: i32, rank: usize) -> SearchResult {
    let id = format!("window-action:{}", entry.id);
    SearchResult {
        record_key: id.clone(),
        id,
        provider_id: SearchProviderId::WindowActions,
        kind: SearchResultKind::WindowAction,
        title: entry.title.to_string(),
        subtitle: Some("Previous window".to_string()),
        path: None,
        action: SearchResultAction::WindowSnap {
            action: entry.action,
        },
        terms: Vec::new(),
        aliases: Vec::new(),
        score,
        // Keeps the provider's order (exact first) through ranking.
        provider_signal: i32::try_from(ENTRIES.len().saturating_sub(rank)).unwrap_or(0),
        match_reason: WINDOW_ACTION_MATCH_REASON.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

/// `has_target`: a previous foreground window is remembered. Without one nothing is offered and the
/// health says why, but only for a query that would otherwise have matched.
pub(crate) fn search_window_actions(
    query: &str,
    limit: usize,
    has_target: bool,
) -> WindowActionsSearchRun {
    let started_at = iso_now();
    let started = Instant::now();
    let matches = matching_entries(query);
    let blocked = !matches.is_empty() && !has_target;
    let results: Vec<SearchResult> = if has_target {
        matches
            .iter()
            .take(limit)
            .enumerate()
            .map(|(rank, (entry, score))| row(entry, *score, rank))
            .collect()
    } else {
        Vec::new()
    };
    let count = results.len();
    WindowActionsSearchRun {
        results,
        timing: applied_timing(
            SearchProviderId::WindowActions,
            started,
            started_at,
            SearchProviderCacheState::Hit,
            count,
        ),
        health: SearchProviderHealth {
            provider_id: SearchProviderId::WindowActions,
            state: if blocked {
                SearchProviderHealthState::Degraded
            } else {
                SearchProviderHealthState::Ready
            },
            reason_code: None,
            message: blocked.then(|| {
                "No previous window to arrange: open search over the window you want to move"
                    .to_string()
            }),
        },
    }
}
