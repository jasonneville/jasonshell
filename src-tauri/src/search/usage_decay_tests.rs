//! ACC-12 Phase 3 RED tests: usage boost decays with a ~30-day half-life; capped at +80; legacy
//! count-only books load; keys stay hash-only.
//!
//! Wire inside `search/usage.rs` (after the tier3c line):
//!   `#[cfg(test)] #[path = "usage_decay_tests.rs"] mod decay_tests;`
//!
//! Required seam (all `pub(crate)` on `UsageBook`, `today`/`day` = whole days since the Unix epoch, UTC):
//!   `fn record_on(&mut self, key: &str, today: u32)`
//!   `fn boost_on(&self, key: &str, today: u32) -> i32`
//!   `fn from_section_value_on(value: &Value, today: u32) -> Option<Self>`
//! `record`, `boost`, `from_section_value` stay as wrappers using the real clock.
//! Stored shape: version 1; each `counts[key]` is `{"n": <count>, "d": <last_used_day>}`. A bare number
//! (legacy) loads with `d = today`.

use super::*;
use serde_json::json;

const DAY: u32 = 20_000;
const KEY: &str = "h1:00000000000000000000000000000001";

fn book_with(count: u32, day: u32) -> UsageBook {
    let mut book = UsageBook::default();
    for _ in 0..count {
        book.record_on(KEY, day);
    }
    book
}

#[test]
fn same_day_boost_matches_the_undecayed_formula() {
    let book = book_with(1, DAY);
    assert_eq!(book.boost_on(KEY, DAY), 12);
    let book = book_with(8, DAY);
    assert_eq!(book.boost_on(KEY, DAY), 12 + 14 * 3);
    assert_eq!(UsageBook::default().boost_on(KEY, DAY), 0);
}

#[test]
fn thirty_days_halves_the_count_and_sixty_quarters_it() {
    let old = book_with(32, DAY);
    let half = book_with(16, DAY);
    let quarter = book_with(8, DAY);
    assert!((old.boost_on(KEY, DAY + 30) - half.boost_on(KEY, DAY)).abs() <= 1);
    assert!((old.boost_on(KEY, DAY + 60) - quarter.boost_on(KEY, DAY)).abs() <= 1);
    assert!(old.boost_on(KEY, DAY + 30) < old.boost_on(KEY, DAY));
}

#[test]
fn boost_never_grows_with_age_and_never_goes_negative() {
    let book = book_with(40, DAY);
    let mut last = i32::MAX;
    for age in [0u32, 1, 7, 30, 90, 365, 3650] {
        let boost = book.boost_on(KEY, DAY + age);
        assert!((0..=MAX_USAGE_BOOST).contains(&boost), "age {age}: {boost}");
        assert!(boost <= last, "age {age}");
        last = boost;
    }
    assert_eq!(
        book.boost_on(KEY, DAY + 3650),
        0,
        "ten years later: forgotten"
    );
}

#[test]
fn a_clock_that_runs_backwards_is_treated_as_zero_age() {
    let book = book_with(8, DAY);
    assert_eq!(book.boost_on(KEY, DAY - 5), book.boost_on(KEY, DAY));
}

#[test]
fn a_new_favourite_overtakes_a_stale_one_quickly() {
    let mut book = UsageBook::default();
    for _ in 0..32 {
        book.record_on("h1:old", DAY);
    }
    let later = DAY + 120; // four half-lives
    for _ in 0..6 {
        book.record_on("h1:new", later);
    }
    assert!(book.boost_on("h1:new", later) > book.boost_on("h1:old", later));
}

#[test]
fn recording_decays_the_old_count_before_adding() {
    let mut book = book_with(32, DAY);
    book.record_on(KEY, DAY + 30); // ~16 + 1
    let expected = book_with(17, DAY).boost_on(KEY, DAY);
    assert!((book.boost_on(KEY, DAY + 30) - expected).abs() <= 1);
}

#[test]
fn the_cap_of_80_still_holds_after_heavy_use() {
    let mut book = UsageBook::default();
    for _ in 0..5000 {
        book.record_on(KEY, DAY);
        assert!(book.boost_on(KEY, DAY) <= MAX_USAGE_BOOST);
    }
    assert_eq!(book.boost_on(KEY, DAY), MAX_USAGE_BOOST);
    assert_eq!(MAX_USAGE_BOOST, 80);
}

#[test]
fn saved_shape_holds_count_and_last_used_day_and_round_trips() {
    let mut book = book_with(3, DAY);
    book.record_on("h1:other", DAY + 2);
    let saved = book.to_section_value();
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["counts"][KEY], json!({ "n": 3, "d": DAY }));
    assert_eq!(saved["counts"]["h1:other"], json!({ "n": 1, "d": DAY + 2 }));
    let restored = UsageBook::from_section_value_on(&saved, DAY + 500).expect("own output loads");
    assert_eq!(restored, book);
    assert_eq!(
        restored.boost_on(KEY, DAY + 30),
        book.boost_on(KEY, DAY + 30)
    );
}

#[test]
fn legacy_count_only_books_load_as_used_today_and_then_decay() {
    let legacy = json!({ "version": 1, "counts": { KEY: 8, "h1:b": 1 } });
    let book = UsageBook::from_section_value_on(&legacy, DAY).expect("legacy numbers still load");
    assert_eq!(book.boost_on(KEY, DAY), 12 + 14 * 3);
    assert_eq!(book.boost_on("h1:b", DAY), 12);
    let fresh = book_with(4, DAY);
    assert!((book.boost_on(KEY, DAY + 30) - fresh.boost_on(KEY, DAY)).abs() <= 1);
    // Migrated on the next save.
    assert_eq!(
        book.to_section_value()["counts"][KEY],
        json!({ "n": 8, "d": DAY })
    );
}

#[test]
fn mixed_legacy_and_new_entries_load_together() {
    let value = json!({ "version": 1, "counts": { KEY: 2, "h1:b": { "n": 5, "d": DAY - 10 } } });
    let book = UsageBook::from_section_value_on(&value, DAY).expect("mixed book loads");
    assert!(book.boost_on(KEY, DAY) > 0 && book.boost_on("h1:b", DAY) > 0);
}

#[test]
fn malformed_entries_are_rejected_like_before() {
    for entry in [
        json!({ "n": 0, "d": DAY }),
        json!({ "n": 1_000_001, "d": DAY }),
        json!({ "n": 1 }),
        json!({ "d": DAY }),
        json!({ "n": "1", "d": DAY }),
        json!({ "n": 1, "d": -1 }),
        json!({ "n": 1, "d": 1.5 }),
        json!([1, DAY]),
        json!(0),
        json!(-1),
        json!(null),
    ] {
        let value = json!({ "version": 1, "counts": { KEY: entry.clone() } });
        assert!(
            UsageBook::from_section_value_on(&value, DAY).is_none(),
            "{entry}"
        );
    }
    let extra = json!({ "version": 1, "counts": {}, "extra": 1 });
    assert!(UsageBook::from_section_value_on(&extra, DAY).is_none());
}

#[test]
fn hash_only_keys_are_unchanged_and_plain_keys_are_still_dropped() {
    let key = hashed_key(r"C:\Users\me\plan.docx");
    assert!(key.starts_with("h1:") && key.len() == 35);
    assert!(!key.contains("plan"));

    let value = json!({ "version": 1, "counts": {
        "C:\\plain\\path.txt": { "n": 4, "d": DAY },
        KEY: { "n": 2, "d": DAY },
    }});
    let book = UsageBook::from_section_value_on(&value, DAY)
        .expect("shape is valid")
        .without_plain_keys();
    let saved = book.to_section_value();
    assert_eq!(saved["counts"].as_object().unwrap().len(), 1);
    assert!(!saved.to_string().contains("plain"));
}

#[test]
fn eviction_still_keeps_the_just_recorded_key_at_the_cap() {
    let mut book = UsageBook::default();
    for index in 0..MAX_USAGE_KEYS {
        let key = format!("h1:{index:032}");
        book.record_on(&key, DAY);
        book.record_on(&key, DAY);
    }
    book.record_on("h1:fresh", DAY + 40);
    let counts = book.to_section_value()["counts"]
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(counts.len(), MAX_USAGE_KEYS);
    assert!(counts.contains_key("h1:fresh"));
}

#[test]
fn a_last_used_day_far_in_the_future_is_clamped_to_today_on_load() {
    let value = json!({ "version": 1, "counts": { KEY: { "n": 32, "d": DAY + 1000 } } });
    let book = UsageBook::from_section_value_on(&value, DAY).expect("loads");
    let fresh = book_with(32, DAY);
    assert_eq!(book.boost_on(KEY, DAY), fresh.boost_on(KEY, DAY));
    // Decays normally afterwards: ~half the count after 30 days, not frozen until day+1000.
    let half = book_with(16, DAY);
    assert!((book.boost_on(KEY, DAY + 30) - half.boost_on(KEY, DAY)).abs() <= 1);
    let saved_day = book.to_section_value()["counts"][KEY]["d"]
        .as_u64()
        .unwrap();
    assert!(
        saved_day <= u64::from(DAY),
        "stored day was clamped, got {saved_day}"
    );
}

#[test]
fn recording_with_an_earlier_clock_keeps_the_later_stored_day() {
    let mut book = UsageBook::default();
    book.record_on(KEY, DAY + 10);
    book.record_on(KEY, DAY); // clock set back
    let entry = &book.to_section_value()["counts"][KEY];
    assert_eq!(
        entry["d"],
        json!(DAY + 10),
        "max(day), never overwritten by an earlier day"
    );
    assert_eq!(entry["n"], json!(2));
}

#[test]
fn a_full_book_of_hashed_keys_with_max_values_stays_small_and_reloads() {
    let mut book = UsageBook::default();
    for index in 0..MAX_USAGE_KEYS {
        let key = format!("h1:{index:032x}");
        book.record_on(&key, u32::MAX);
    }
    let saved = book.to_section_value();
    assert_eq!(saved["counts"].as_object().unwrap().len(), MAX_USAGE_KEYS);
    assert!(
        saved.to_string().len() < 128 * 1024,
        "{}",
        saved.to_string().len()
    );
    assert!(UsageBook::from_section_value_on(&saved, u32::MAX).is_some());
}
