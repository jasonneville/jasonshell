//! Tier 3 item 3 (R5) RED tests: Rust-side usage ranking maths and its section round trip.
//!
//! UNWIRED on purpose. Wire in `search/mod.rs`:
//!   `pub(crate) mod usage;`
//!   `#[cfg(test)] mod usage_tier3_tests;`

use super::usage::{UsageBook, MAX_USAGE_BOOST};
use serde_json::json;

#[test]
fn an_unseen_key_has_no_boost() {
    assert_eq!(UsageBook::default().boost("app:code"), 0);
}

#[test]
fn boost_grows_with_use_is_monotonic_and_capped() {
    let mut book = UsageBook::default();
    let mut last = 0;
    for _ in 0..5000 {
        book.record("app:code");
        let boost = book.boost("app:code");
        assert!(boost >= last, "boost must never shrink with more use");
        assert!(boost <= MAX_USAGE_BOOST);
        last = boost;
    }
    assert_eq!(MAX_USAGE_BOOST, 80);
    assert_eq!(last, MAX_USAGE_BOOST, "heavy use reaches the cap");
    book.record("app:code");
    assert_eq!(book.boost("app:code"), MAX_USAGE_BOOST);
}

#[test]
fn the_first_use_gives_a_positive_boost() {
    let mut book = UsageBook::default();
    book.record("folder:work");
    assert!(book.boost("folder:work") > 0);
    assert_eq!(book.boost("folder:other"), 0);
}

#[test]
fn counts_saturate_instead_of_overflowing() {
    let value = json!({ "version": 1, "counts": { "a": 1_000_000 } });
    let mut book = UsageBook::from_section_value(&value).unwrap();
    book.record("a");
    let saved = book.to_section_value();
    assert_eq!(saved["counts"]["a"]["n"], 1_000_000);
}

#[test]
fn the_book_holds_at_most_1000_keys_and_evicts_the_least_used_first() {
    let mut book = UsageBook::default();
    for index in 0..1000 {
        let key = format!("key-{index:04}");
        book.record(&key);
        book.record(&key); // count 2
    }
    book.record("key-0500"); // 3
    book.record("fresh-key"); // 1: pushes the book over the cap
    let counts = book.to_section_value()["counts"]
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(counts.len(), 1000);
    assert!(
        counts.contains_key("fresh-key"),
        "the key just recorded is never its own victim"
    );
    assert!(
        counts.contains_key("key-0500"),
        "the most used entry is never the victim"
    );
    let evicted: Vec<_> = (0..1000)
        .map(|i| format!("key-{i:04}"))
        .filter(|key| !counts.contains_key(key))
        .collect();
    assert_eq!(
        evicted,
        ["key-0000"],
        "ties evict the smallest key, deterministically"
    );
}

#[test]
fn keys_over_256_chars_and_empty_keys_are_ignored() {
    let mut book = UsageBook::default();
    book.record(&"k".repeat(257));
    book.record("");
    assert!(book.to_section_value()["counts"]
        .as_object()
        .unwrap()
        .is_empty());
    book.record(&"k".repeat(256));
    assert_eq!(
        book.to_section_value()["counts"].as_object().unwrap().len(),
        1
    );
}

#[test]
fn the_section_value_has_the_exact_validated_shape_and_round_trips() {
    let mut book = UsageBook::default();
    book.record("app:code");
    book.record("app:code");
    book.record("folder:work");
    let value = book.to_section_value();
    assert_eq!(value["version"], 1);
    let counts = value["counts"].as_object().expect("counts object");
    assert_eq!(counts.len(), 2);
    assert_eq!(counts["app:code"]["n"], 2);
    assert_eq!(counts["folder:work"]["n"], 1);
    assert!(counts["app:code"]["d"].is_u64(), "last-used day is stored");
    let restored = UsageBook::from_section_value(&value).unwrap();
    assert_eq!(restored.boost("app:code"), book.boost("app:code"));
    assert_eq!(restored.to_section_value(), value);
}

#[test]
fn from_section_value_rejects_every_shape_the_store_rejects() {
    for value in [
        json!(null),
        json!([]),
        json!({}),
        json!({ "version": 2, "counts": {} }),
        json!({ "version": 1, "counts": [] }),
        json!({ "version": 1, "counts": { "a": 0 } }),
        json!({ "version": 1, "counts": { "a": -1 } }),
        json!({ "version": 1, "counts": { "a": 1.5 } }),
        json!({ "version": 1, "counts": { "a": 1_000_001 } }),
        json!({ "version": 1, "counts": { "": 1 } }),
        json!({ "version": 1, "counts": { "a": 1 }, "extra": 1 }),
    ] {
        assert!(UsageBook::from_section_value(&value).is_none(), "{value}");
    }
}
