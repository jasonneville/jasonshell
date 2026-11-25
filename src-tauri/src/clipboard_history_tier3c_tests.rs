//! Tier 3 item 3 hardening tests, round 3: the own-write guard, offer readiness, own-write sequence maths and the listener's
//! decision table for formats and DWORDs. They share the process-wide clipboard globals with the tier3b tests, so they use the
//! same serial lock.
//!
//! Wired in `main.rs`:
//!   `#[cfg(test)] #[path = "clipboard_history_tier3c_tests.rs"] mod clipboard_history_tier3c_tests;`

use crate::clipboard_history::{
    blocks_text_read, is_hard_exclusion_format, is_permission_format, offer, offer_readiness,
    own_write_sequences, own_writes_in_flight, shared, ObservedFormat, OfferReadiness,
    OwnWriteGuard, CAPTURE_DEBOUNCE, MAX_OWN_WRITE_WAIT, OWN_WRITE_RECHECK,
};
use crate::clipboard_history::{row_is_live, ClipboardClearReason};
use crate::clipboard_history_tier3b_tests::{excluded, format, observation, SharedHistory, SERIAL};
use std::sync::MutexGuard;
use std::time::Duration;

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn formats(items: &[(&str, Option<u32>)]) -> Vec<ObservedFormat> {
    items
        .iter()
        .map(|(name, dword)| format(name, *dword))
        .collect()
}

// ---- the guard --------------------------------------------------------------------------------

#[test]
fn the_guard_holds_an_own_write_in_flight_for_its_whole_life() {
    let _serial = serial();
    let base = own_writes_in_flight();
    let guard = OwnWriteGuard::begin();
    assert_eq!(own_writes_in_flight(), base + 1);
    drop(guard);
    assert_eq!(own_writes_in_flight(), base);
}

#[test]
fn nested_guards_count_and_release_independently_in_any_order() {
    let _serial = serial();
    let base = own_writes_in_flight();
    let outer = OwnWriteGuard::begin();
    let inner = OwnWriteGuard::begin();
    assert_eq!(own_writes_in_flight(), base + 2);
    drop(outer);
    assert_eq!(
        own_writes_in_flight(),
        base + 1,
        "the inner write is still running"
    );
    drop(inner);
    assert_eq!(own_writes_in_flight(), base);
}

#[test]
fn a_panicking_write_still_releases_its_guard() {
    let _serial = serial();
    let base = own_writes_in_flight();
    let outcome = std::panic::catch_unwind(|| {
        let _guard = OwnWriteGuard::begin();
        panic!("the write failed");
    });
    assert!(outcome.is_err());
    assert_eq!(
        own_writes_in_flight(),
        base,
        "an unwound write must not keep the listener blocked"
    );
}

#[test]
fn nothing_is_captured_while_a_guard_is_alive_and_capture_resumes_after() {
    let _shared = SharedHistory::enabled();
    let guard = OwnWriteGuard::begin();
    assert!(!offer(&observation(8_000_001, "copied meanwhile", vec![])));
    assert_eq!(shared().len(), 0);
    drop(guard);
    assert!(offer(&observation(8_000_002, "copied after", vec![])));
    assert_eq!(shared().len(), 1);
}

// ---- own-write sequence maths -----------------------------------------------------------------

#[test]
fn sequences_of_an_own_write_cover_every_bump_in_order() {
    assert_eq!(own_write_sequences(10, 11), vec![11]);
    assert_eq!(own_write_sequences(10, 13), vec![11, 12, 13]);
    assert!(
        own_write_sequences(10, 10).is_empty(),
        "no change, nothing noted"
    );
    assert!(
        own_write_sequences(10, 0).is_empty(),
        "a zero counter is a failed read"
    );
}

#[test]
fn sequence_numbers_wrap_around_u32() {
    assert_eq!(own_write_sequences(u32::MAX - 1, 1), vec![u32::MAX, 0, 1]);
    assert_eq!(own_write_sequences(u32::MAX, 1), vec![0, 1]);
}

#[test]
fn a_counter_that_moved_backwards_or_far_notes_only_the_latest() {
    assert_eq!(own_write_sequences(100, 50), vec![50]);
    assert_eq!(own_write_sequences(1, 3_000_000), vec![3_000_000]);
}

#[test]
fn a_long_burst_notes_only_the_newest_eight_sequences() {
    let noted = own_write_sequences(0, 100);
    assert_eq!(noted.len(), 8);
    assert_eq!(noted.first(), Some(&93));
    assert_eq!(noted.last(), Some(&100));
}

// ---- readiness --------------------------------------------------------------------------------

#[test]
fn readiness_never_reads_while_an_own_write_runs_and_gives_up_after_two_seconds() {
    assert_eq!(MAX_OWN_WRITE_WAIT, Duration::from_secs(2));
    assert_eq!(CAPTURE_DEBOUNCE, Duration::from_millis(120));
    assert_eq!(OWN_WRITE_RECHECK, Duration::from_millis(50));
    assert_eq!(offer_readiness(0, Duration::ZERO), OfferReadiness::Ready);
    assert_eq!(
        offer_readiness(0, Duration::from_secs(60)),
        OfferReadiness::Ready
    );
    assert_eq!(
        offer_readiness(1, Duration::ZERO),
        OfferReadiness::WaitForOwnWrite
    );
    assert_eq!(
        offer_readiness(3, Duration::from_millis(1_999)),
        OfferReadiness::WaitForOwnWrite
    );
    assert_eq!(
        offer_readiness(1, MAX_OWN_WRITE_WAIT),
        OfferReadiness::GiveUp
    );
    assert_eq!(
        offer_readiness(1, Duration::from_secs(60)),
        OfferReadiness::GiveUp
    );
}

// ---- listener decision table ------------------------------------------------------------------

#[test]
fn a_truncated_enumeration_blocks_the_text_read_even_with_harmless_formats() {
    assert!(blocks_text_read(&[], true));
    assert!(blocks_text_read(
        &formats(&[("CF_UNICODETEXT", None)]),
        true
    ));
    assert!(!blocks_text_read(
        &formats(&[("CF_UNICODETEXT", None)]),
        false
    ));
    assert!(!blocks_text_read(&[], false));
}

#[test]
fn listener_decision_table_for_formats_and_dwords() {
    // (name, dword, text read must be blocked)
    let table: &[(&str, Option<u32>, bool)] = &[
        ("ExcludeClipboardContentFromMonitorProcessing", None, true),
        (
            "ExcludeClipboardContentFromMonitorProcessing",
            Some(0),
            true,
        ),
        (
            "ExcludeClipboardContentFromMonitorProcessing",
            Some(1),
            true,
        ),
        ("Clipboard Viewer Ignore", None, true),
        ("Clipboard Viewer Ignore", Some(1), true),
        ("CanIncludeInClipboardHistory", Some(0), true),
        ("CanIncludeInClipboardHistory", None, true),
        ("CanIncludeInClipboardHistory", Some(1), false),
        ("CanIncludeInClipboardHistory", Some(7), false),
        ("CanUploadToCloudClipboard", Some(0), true),
        ("CanUploadToCloudClipboard", None, true),
        ("CanUploadToCloudClipboard", Some(1), false),
        ("CF_UNICODETEXT", None, false),
        ("HTML Format", Some(0), false),
        ("SomeVendorFormat", None, false),
    ];
    for (name, dword, blocked) in table {
        assert_eq!(
            blocks_text_read(&formats(&[(name, *dword)]), false),
            *blocked,
            "{name} {dword:?}"
        );
    }
}

#[test]
fn one_blocking_format_among_allowing_ones_blocks() {
    let mixed = formats(&[
        ("CanIncludeInClipboardHistory", Some(1)),
        ("CF_UNICODETEXT", None),
        ("CanUploadToCloudClipboard", Some(0)),
    ]);
    assert!(blocks_text_read(&mixed, false));
}

#[test]
fn format_classification_helpers_are_case_insensitive_and_disjoint() {
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "clipboard viewer ignore",
    ] {
        assert!(is_hard_exclusion_format(name), "{name}");
        assert!(!is_permission_format(name), "{name}");
    }
    for name in ["CanIncludeInClipboardHistory", "CANUPLOADTOCLOUDCLIPBOARD"] {
        assert!(is_permission_format(name), "{name}");
        assert!(!is_hard_exclusion_format(name), "{name}");
    }
    for name in ["CF_UNICODETEXT", "", "Clipboard Viewer"] {
        assert!(
            !is_permission_format(name) && !is_hard_exclusion_format(name),
            "{name:?}"
        );
    }
}

#[test]
fn the_read_decision_and_the_capture_decision_agree() {
    for (name, dword) in [
        ("CanIncludeInClipboardHistory", None),
        ("CanIncludeInClipboardHistory", Some(0)),
        ("CanIncludeInClipboardHistory", Some(1)),
        ("Clipboard Viewer Ignore", None),
        ("CF_UNICODETEXT", None),
    ] {
        let list = formats(&[(name, dword)]);
        let blocked = blocks_text_read(&list, false);
        let obs = observation(1, "text", list);
        assert_eq!(
            excluded(&obs),
            blocked,
            "{name} {dword:?}: the listener must not read what the decision would drop"
        );
    }
}

// ---- row_is_live: rows of a purged history are dead --------------------------------------------

#[test]
fn a_row_of_a_live_entry_is_live_and_a_removed_or_unknown_one_is_not() {
    let _shared = SharedHistory::enabled();
    let id = shared()
        .record("preview source".to_string())
        .expect("recorded");
    let row = format!("clipboard:{id}");
    assert!(row_is_live(&row));
    assert!(!row_is_live("clipboard:no-such-entry"));
    assert!(!row_is_live(&id), "the bare entry id is not a row id");
    assert!(!row_is_live("file:"), "only clipboard rows are ever live");
    assert!(!row_is_live(""));
    assert!(shared().remove(&id));
    assert!(!row_is_live(&row), "a deleted entry's row is dead");
}

#[test]
fn every_clear_reason_kills_the_rows_it_cleared() {
    for reason in [
        ClipboardClearReason::SessionLock,
        ClipboardClearReason::Disabled,
        ClipboardClearReason::Exit,
    ] {
        let _shared = SharedHistory::enabled();
        let id = shared().record("text".to_string()).expect("recorded");
        let row = format!("clipboard:{id}");
        assert!(row_is_live(&row));
        shared().clear(reason);
        assert!(!row_is_live(&row), "{reason:?}");
    }
}

#[test]
fn a_disabled_history_has_no_live_rows() {
    let _shared = SharedHistory::enabled();
    let id = shared().record("text".to_string()).expect("recorded");
    shared().set_enabled(false);
    assert!(!row_is_live(&format!("clipboard:{id}")));
}
