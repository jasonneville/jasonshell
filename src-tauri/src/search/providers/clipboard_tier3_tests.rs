//! Tier 3 item 3 (R2) RED tests: the clipboard search provider.
//!
//! UNWIRED on purpose. Wire in `providers/mod.rs`:
//!   `pub(crate) mod clipboard;`
//!   `#[cfg(test)] mod clipboard_tier3_tests;`
//! The provider only ever emits previews and opaque entry ids; full text stays in `ClipboardHistory`.

use super::clipboard::{search_clipboard, ClipboardSearchInput};
use crate::clipboard_history::{ClipboardHistory, MAX_ENTRY_BYTES, PREVIEW_CHARS};
use crate::search::contracts::{
    SearchProviderCacheState, SearchProviderHealthState, SearchProviderId, SearchResultAction,
    SearchResultKind,
};

fn history(texts: &[&str]) -> ClipboardHistory {
    let mut history = ClipboardHistory::new();
    history.set_enabled(true);
    for text in texts {
        history.record((*text).to_string()).unwrap();
    }
    history
}

fn on(scope_clipboard: bool) -> ClipboardSearchInput {
    ClipboardSearchInput {
        enabled: true,
        scope_clipboard,
    }
}

#[test]
fn the_clip_prefix_lists_newest_first() {
    let history = history(&["alpha", "beta", "gamma"]);
    let run = search_clipboard("clip ", 10, &on(false), &history);
    let titles: Vec<_> = run.results.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["gamma", "beta", "alpha"]);
    assert_eq!(run.timing.provider_id, SearchProviderId::Clipboard);
    assert_eq!(run.health.provider_id, SearchProviderId::Clipboard);
    assert_eq!(run.health.state, SearchProviderHealthState::Ready);
}

#[test]
fn text_after_the_prefix_filters_case_insensitively() {
    let history = history(&["Invoice 2026", "groceries", "invoice draft"]);
    let run = search_clipboard("CLIP invoice", 10, &on(false), &history);
    assert_eq!(run.results.len(), 2);
    assert!(run
        .results
        .iter()
        .all(|r| r.title.to_lowercase().contains("invoice")));
}

#[test]
fn without_the_prefix_or_scope_nothing_is_returned_even_for_matching_text() {
    let history = history(&["invoice"]);
    for query in ["invoice", "clipinvoice", "clip", "cli", ""] {
        assert!(
            search_clipboard(query, 10, &on(false), &history)
                .results
                .is_empty(),
            "{query:?}"
        );
    }
}

#[test]
fn the_clipboard_scope_searches_without_a_prefix() {
    let history = history(&["invoice 7", "other"]);
    let run = search_clipboard("invoice", 10, &on(true), &history);
    assert_eq!(run.results.len(), 1);
    let all = search_clipboard("", 10, &on(true), &history);
    assert_eq!(
        all.results.len(),
        2,
        "an empty query in the scope lists history"
    );
}

#[test]
fn disabled_history_returns_nothing_and_reports_disabled() {
    let history = history(&["secret"]);
    let input = ClipboardSearchInput {
        enabled: false,
        scope_clipboard: true,
    };
    let run = search_clipboard("clip ", 10, &input, &history);
    assert!(run.results.is_empty());
    assert_eq!(run.health.state, SearchProviderHealthState::Disabled);
    assert_eq!(run.timing.cache, SearchProviderCacheState::Disabled);
}

#[test]
fn rows_carry_an_opaque_id_and_never_the_full_text() {
    let secret = format!("hunter2 {} END-OF-SECRET", "padding ".repeat(60));
    let history = history(&[secret.as_str()]);
    let run = search_clipboard("clip hunter2", 10, &on(false), &history);
    let row = &run.results[0];
    assert_eq!(row.provider_id, SearchProviderId::Clipboard);
    assert_eq!(row.kind, SearchResultKind::Clipboard);
    assert_eq!(row.subtitle.as_deref(), Some("Clipboard"));
    assert!(row.path.is_none());
    let SearchResultAction::ClipboardEntry { entry_id } = &row.action else {
        panic!("clipboard rows use ClipboardEntry, got {:?}", row.action);
    };
    assert!(!entry_id.contains("hunter2"));
    assert_eq!(row.id, format!("clipboard:{entry_id}"));
    assert_eq!(row.record_key, row.id);
    assert!(row.title.chars().count() <= PREVIEW_CHARS + 1);

    let json = serde_json::to_string(row).unwrap();
    assert!(
        !json.contains("END-OF-SECRET"),
        "full clipboard text reached the serialized row"
    );
}

#[test]
fn rows_are_single_line() {
    let history = history(&["line one\nline two\r\n\tline three"]);
    let run = search_clipboard("clip ", 10, &on(false), &history);
    assert_eq!(run.results[0].title, "line one line two line three");
    let json = serde_json::to_string(&run.results[0]).unwrap();
    assert!(!json.contains("\n") && !json.contains("\r"));
}

#[test]
fn limit_is_honoured_and_zero_limit_returns_nothing() {
    let history = history(&["a1", "a2", "a3", "a4"]);
    assert_eq!(
        search_clipboard("clip ", 2, &on(false), &history)
            .results
            .len(),
        2
    );
    assert!(search_clipboard("clip ", 0, &on(false), &history)
        .results
        .is_empty());
}

#[test]
fn a_match_beyond_the_preview_is_still_found_but_only_the_preview_is_shown() {
    let long = format!("{} needle-at-the-end", "x".repeat(400));
    let history = history(&[long.as_str()]);
    let run = search_clipboard("clip needle-at-the-end", 10, &on(false), &history);
    assert_eq!(run.results.len(), 1);
    assert!(!run.results[0].title.contains("needle-at-the-end"));
}

#[test]
fn the_provider_does_not_mutate_or_dedupe_history() {
    let history = history(&["same", "other"]);
    let before = history.len();
    let _ = search_clipboard("clip same", 10, &on(false), &history);
    assert_eq!(history.len(), before);
}

#[test]
fn oversized_entries_never_reach_the_provider() {
    let mut history = history(&[]);
    assert!(history.record("z".repeat(MAX_ENTRY_BYTES + 1)).is_none());
    assert!(search_clipboard("clip z", 10, &on(false), &history)
        .results
        .is_empty());
}
