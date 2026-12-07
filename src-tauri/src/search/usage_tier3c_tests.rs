//! Tier 3 item 3 hardening tests for the saved usage book: keys are hashed (the saved book never names a path, folder, app
//! location or URL), legacy plain keys are dropped, and rows that must never be counted are not.
//!
//! Wired inside `search/usage.rs` (private `hashed_key` and `without_plain_keys` are used):
//!   `#[cfg(test)] #[path = "usage_tier3c_tests.rs"] mod tier3c_tests;`

use super::*;
use crate::search::contracts::{SearchResultAction, SearchResultKind};
use serde_json::json;

fn row(
    id: &str,
    record_key: &str,
    provider: SearchProviderId,
    kind: SearchResultKind,
) -> SearchResult {
    SearchResult {
        id: id.to_string(),
        provider_id: provider,
        kind,
        title: id.to_string(),
        subtitle: None,
        path: None,
        action: SearchResultAction::OpenFile {
            path: "C:\\x".to_string(),
        },
        terms: Vec::new(),
        aliases: Vec::new(),
        score: 1,
        provider_signal: 0,
        match_reason: "prefix".to_string(),
        record_key: record_key.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

fn file(record_key: &str) -> SearchResult {
    row(
        "everything:f",
        record_key,
        SearchProviderId::Everything,
        SearchResultKind::File,
    )
}

#[test]
fn keys_are_a_prefixed_fixed_width_hash_and_never_the_identity() {
    let path = "C:\\Users\\me\\Secret Project\\plan.docx";
    let key = usage_key(&file(path)).expect("a file row is counted");
    assert!(key.starts_with("h1:"), "{key}");
    assert_eq!(key.len(), 3 + 32);
    assert!(key[3..]
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    for leak in ["Secret", "plan", "Users", "docx", "C:"] {
        assert!(!key.contains(leak), "{key} leaks {leak}");
    }
}

#[test]
fn equal_identities_hash_equally_and_different_ones_differ() {
    assert_eq!(usage_key(&file("a")), usage_key(&file("a")));
    assert_ne!(usage_key(&file("a")), usage_key(&file("b")));
    assert_eq!(hashed_key("a"), hashed_key("a"));
    assert_ne!(hashed_key("a"), hashed_key("A"));
}

#[test]
fn a_very_long_identity_is_still_counted_under_a_short_key() {
    let key = usage_key(&file(&"p".repeat(5000))).expect("counted");
    assert_eq!(key.len(), 35);
}

#[test]
fn an_empty_record_key_falls_back_to_the_row_id_and_nothing_at_all_is_not_counted() {
    let by_id = usage_key(&file("")).expect("falls back to the id");
    assert_eq!(by_id, hashed_key("everything:f"));
    let mut nothing = file("");
    nothing.id = "  ".to_string();
    assert_eq!(usage_key(&nothing), None);
}

#[test]
fn rows_that_must_never_be_counted_have_no_key() {
    let clip = row(
        "clipboard:c-1",
        "clipboard:c-1",
        SearchProviderId::Clipboard,
        SearchResultKind::Clipboard,
    );
    let snap = row(
        "window-action:left",
        "window-action:left",
        SearchProviderId::WindowActions,
        SearchResultKind::WindowAction,
    );
    let calculator = row(
        "calculator",
        "calculator:42",
        SearchProviderId::Calculator,
        SearchResultKind::Calculator,
    );
    let web = row(
        "web:search",
        "web:search:secret words",
        SearchProviderId::Web,
        SearchResultKind::Web,
    );
    let window = row(
        "window:4660",
        "window:4660",
        SearchProviderId::OpenWindows,
        SearchResultKind::Window,
    );
    let template = row(
        "plugin:links:gh:svelte",
        "plugin:links:gh:svelte",
        SearchProviderId::Plugins,
        SearchResultKind::Web,
    );
    for skipped in [clip, snap, calculator, web, window, template] {
        assert_eq!(usage_key(&skipped), None, "{}", skipped.id);
    }
    let static_plugin = row(
        "plugin:links:docs",
        "plugin:links:docs",
        SearchProviderId::Plugins,
        SearchResultKind::Web,
    );
    assert!(usage_key(&static_plugin).is_some());
}

#[test]
fn plain_legacy_keys_are_dropped_and_hashed_ones_survive() {
    let kept = hashed_key("C:\\keep");
    let mut book = UsageBook::default();
    book.record(&kept);
    book.record("C:\\Users\\me\\old plain key.docx");
    book.record("app:legacy");
    let cleaned = book.without_plain_keys();
    let saved = cleaned.to_section_value();
    let counts = saved["counts"].as_object().unwrap();
    assert_eq!(counts.len(), 1);
    assert!(counts.contains_key(&kept));
    assert!(!saved.to_string().contains("old plain key"));
}

#[test]
fn a_book_loaded_from_a_section_with_only_plain_keys_is_empty_after_cleaning() {
    let value = json!({ "version": 1, "counts": { "C:\\a\\b.txt": 3, "folder:work": 9 } });
    let book = UsageBook::from_section_value(&value)
        .expect("the section shape is valid")
        .without_plain_keys();
    assert_eq!(book.to_section_value()["counts"], json!({}));
    assert_eq!(book.boost("C:\\a\\b.txt"), 0);
}

#[test]
fn boost_follows_the_hashed_key_of_a_row_not_its_plain_identity() {
    let mut book = UsageBook::default();
    let row = file("C:\\data\\report.docx");
    let key = usage_key(&row).expect("counted");
    book.record(&key);
    assert!(book.boost(&key) > 0);
    assert_eq!(book.boost("C:\\data\\report.docx"), 0);
}
