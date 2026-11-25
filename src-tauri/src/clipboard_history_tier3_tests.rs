//! Tier 3 item 3 (R2) RED tests: clipboard history store, capture decision, own-write ledger.
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod clipboard_history;`
//!   `#[cfg(test)] #[path = "clipboard_history_tier3_tests.rs"] mod clipboard_history_tier3_tests;`
//! Security posture under test: text only, memory only, default OFF, never serialized or logged, 25 x 16 KiB,
//! cleared on disable / lock / exit, excluded formats and our own writes never captured.

use crate::clipboard_history::{
    decide_capture, CaptureDecision, ClipboardClearReason, ClipboardHistory, ClipboardObservation,
    ObservedFormat, OwnWriteLedger, SkipReason, MAX_ENTRIES, MAX_ENTRY_BYTES, PREVIEW_CHARS,
};
use serde::Serialize;
use std::collections::HashSet;
use std::marker::PhantomData;

fn enabled() -> ClipboardHistory {
    let mut history = ClipboardHistory::new();
    history.set_enabled(true);
    history
}

fn format(name: &str, dword: Option<u32>) -> ObservedFormat {
    ObservedFormat {
        name: name.to_string(),
        dword,
    }
}

fn observation(text: Option<&str>, formats: Vec<ObservedFormat>) -> ClipboardObservation {
    ClipboardObservation {
        sequence: 100,
        text: text.map(str::to_string),
        formats,
        owner_is_self: false,
    }
}

fn decide(obs: &ClipboardObservation) -> CaptureDecision {
    decide_capture(obs, &OwnWriteLedger::new())
}

// ---- default off, enable/disable --------------------------------------------------------------

#[test]
fn history_is_off_and_empty_by_default_and_records_nothing_while_off() {
    let mut history = ClipboardHistory::new();
    assert!(!history.is_enabled());
    assert_eq!(history.record("secret".to_string()), None);
    assert_eq!(history.len(), 0);
    assert!(history.search("", 10).is_empty());
}

#[test]
fn disabling_clears_everything_immediately() {
    let mut history = enabled();
    history.record("one".to_string()).unwrap();
    history.record("two".to_string()).unwrap();
    history.set_enabled(false);
    assert_eq!(history.len(), 0);
    assert!(history.search("", 10).is_empty());
    history.set_enabled(true);
    assert_eq!(history.len(), 0, "re-enabling never resurrects old entries");
}

#[test]
fn lock_and_exit_clear_but_keep_the_enabled_flag_for_lock() {
    let mut history = enabled();
    history.record("one".to_string()).unwrap();
    history.clear(ClipboardClearReason::SessionLock);
    assert_eq!(history.len(), 0);
    assert!(history.is_enabled(), "lock clears data, not the setting");
    history.record("two".to_string()).unwrap();
    history.clear(ClipboardClearReason::Exit);
    assert_eq!(history.len(), 0);
}

#[test]
fn cleared_entry_ids_no_longer_resolve() {
    let mut history = enabled();
    let id = history.record("remember me".to_string()).unwrap();
    assert_eq!(history.text(&id).as_deref(), Some("remember me"));
    history.clear(ClipboardClearReason::Disabled);
    assert_eq!(history.text(&id), None);
}

// ---- caps, dedupe, ordering -------------------------------------------------------------------

#[test]
fn keeps_only_the_newest_25_entries_newest_first() {
    let mut history = enabled();
    for index in 0..40 {
        history.record(format!("entry {index}")).unwrap();
    }
    assert_eq!(history.len(), MAX_ENTRIES);
    assert_eq!(MAX_ENTRIES, 25);
    let all = history.search("", 100);
    assert_eq!(all.len(), 25);
    assert_eq!(all[0].preview, "entry 39");
    assert_eq!(all[24].preview, "entry 15");
}

#[test]
fn entries_over_16_kib_are_skipped_not_truncated() {
    let mut history = enabled();
    assert_eq!(MAX_ENTRY_BYTES, 16 * 1024);
    let exact = "a".repeat(MAX_ENTRY_BYTES);
    let over = "a".repeat(MAX_ENTRY_BYTES + 1);
    assert!(history.record(exact.clone()).is_some());
    assert_eq!(history.record(over), None);
    assert_eq!(history.len(), 1);
    let id = history.search("", 1)[0].id.clone();
    assert_eq!(
        history.text(&id),
        Some(exact),
        "stored text is byte for byte"
    );
}

#[test]
fn the_size_cap_counts_bytes_not_chars() {
    let mut history = enabled();
    let multibyte = "é".repeat(MAX_ENTRY_BYTES / 2 + 1); // 2 bytes each => 16386 bytes
    assert_eq!(history.record(multibyte), None);
    let fits = "é".repeat(MAX_ENTRY_BYTES / 2);
    assert!(history.record(fits).is_some());
}

#[test]
fn empty_and_whitespace_only_text_is_not_recorded() {
    let mut history = enabled();
    for text in ["", " ", "\t\r\n", "\u{a0}\u{2003}"] {
        assert_eq!(history.record(text.to_string()), None, "{text:?}");
    }
    assert_eq!(history.len(), 0);
}

#[test]
fn a_repeat_moves_the_existing_entry_to_the_front_keeping_its_id() {
    let mut history = enabled();
    let first = history.record("alpha".to_string()).unwrap();
    history.record("beta".to_string()).unwrap();
    history.record("gamma".to_string()).unwrap();
    let again = history.record("alpha".to_string()).unwrap();
    assert_eq!(again, first);
    let order: Vec<String> = history
        .search("", 10)
        .into_iter()
        .map(|entry| entry.preview)
        .collect();
    assert_eq!(order, ["alpha", "gamma", "beta"]);
    assert_eq!(history.len(), 3);
}

#[test]
fn dedupe_is_exact_so_case_and_whitespace_variants_stay_distinct() {
    let mut history = enabled();
    history.record("Hello".to_string()).unwrap();
    history.record("hello".to_string()).unwrap();
    history.record("hello ".to_string()).unwrap();
    assert_eq!(history.len(), 3);
}

#[test]
fn a_repeated_entry_is_refreshed_and_outlives_older_fillers() {
    let mut history = enabled();
    history.record("keeper".to_string()).unwrap();
    for index in 0..24 {
        history.record(format!("filler {index}")).unwrap();
    }
    history.record("keeper".to_string()).unwrap();
    for index in 24..40 {
        history.record(format!("filler {index}")).unwrap();
    }
    assert_eq!(history.len(), 25);
    assert_eq!(
        history.search("keeper", 10).len(),
        1,
        "refreshed, so still inside the newest 25"
    );
    assert!(
        history
            .search("filler 0", 10)
            .iter()
            .all(|m| m.preview != "filler 0"),
        "the oldest filler was evicted"
    );
}

#[test]
fn ids_are_unique_opaque_and_never_reused_or_derived_from_text() {
    let mut history = enabled();
    let mut seen = HashSet::new();
    for index in 0..100 {
        let text = format!("hunter2-{index}");
        let id = history.record(text.clone()).unwrap();
        assert!(!id.contains("hunter2"), "id leaks text: {id}");
        assert!(!id.is_empty() && id.len() <= 64);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{id}"
        );
        seen.insert(id);
    }
    assert_eq!(seen.len(), 100, "evicted ids are not reused");
}

#[test]
fn remove_deletes_one_entry_by_id_only() {
    let mut history = enabled();
    let a = history.record("a-text".to_string()).unwrap();
    let b = history.record("b-text".to_string()).unwrap();
    assert!(history.remove(&a));
    assert!(!history.remove(&a), "second remove is a no-op");
    assert!(!history.remove("not-an-id"));
    assert_eq!(history.text(&a), None);
    assert_eq!(history.text(&b).as_deref(), Some("b-text"));
}

// ---- previews and search ----------------------------------------------------------------------

#[test]
fn preview_is_single_line_collapsed_and_trimmed() {
    let mut history = enabled();
    history
        .record("  line one\r\nline\ttwo \u{0}\u{7}  three  ".to_string())
        .unwrap();
    let preview = history.search("", 1)[0].preview.clone();
    assert_eq!(preview, "line one line two three");
    assert!(!preview.chars().any(|c| c.is_control()));
}

#[test]
fn preview_is_cut_at_120_chars_on_a_char_boundary_with_an_ellipsis() {
    let mut history = enabled();
    assert_eq!(PREVIEW_CHARS, 120);
    history.record("🙂".repeat(500)).unwrap();
    let preview = history.search("", 1)[0].preview.clone();
    assert_eq!(preview.chars().count(), PREVIEW_CHARS + 1);
    assert!(preview.ends_with('…'));
    assert!(preview.starts_with('🙂'));
}

#[test]
fn a_short_entry_has_no_ellipsis_and_the_full_text_is_only_available_by_id() {
    let mut history = enabled();
    let long = format!("{} tail", "word ".repeat(100));
    let id = history.record(long.clone()).unwrap();
    let entry = &history.search("", 1)[0];
    assert!(entry.preview.chars().count() <= PREVIEW_CHARS + 1);
    assert_eq!(history.text(&id), Some(long));
    history.record("short".to_string()).unwrap();
    assert_eq!(history.search("short", 1)[0].preview, "short");
}

#[test]
fn search_is_case_insensitive_substring_over_the_full_text_and_honours_limit() {
    let mut history = enabled();
    history.record("Invoice 2026-001".to_string()).unwrap();
    history.record("grocery list".to_string()).unwrap();
    history
        .record(format!("{} NEEDLE here", "x".repeat(300)))
        .unwrap();
    assert_eq!(history.search("INVOICE", 10).len(), 1);
    assert_eq!(
        history.search("needle", 10).len(),
        1,
        "match beyond the preview must still be found"
    );
    assert_eq!(history.search("zzz", 10).len(), 0);
    assert_eq!(history.search("", 2).len(), 2);
    assert_eq!(history.search("", 0).len(), 0);
}

// ---- never serialized, never logged -----------------------------------------------------------

struct Probe<T>(PhantomData<T>);
trait ViaSerialize {
    fn is_serialize(&self) -> bool;
}
impl<T: Serialize> ViaSerialize for Probe<T> {
    fn is_serialize(&self) -> bool {
        true
    }
}
trait ViaFallback {
    fn is_serialize(&self) -> bool;
}
impl<T> ViaFallback for &Probe<T> {
    fn is_serialize(&self) -> bool {
        false
    }
}

#[test]
fn the_history_type_is_not_serializable() {
    assert!(!(&Probe::<ClipboardHistory>(PhantomData)).is_serialize());
    // Sanity check the probe itself so it cannot pass vacuously.
    assert!((&Probe::<String>(PhantomData)).is_serialize());
}

#[test]
fn debug_output_never_contains_stored_text_or_previews() {
    let mut history = enabled();
    history
        .record("hunter2-super-secret-token".to_string())
        .unwrap();
    let rendered = format!("{history:?}");
    assert!(!rendered.contains("hunter2"), "{rendered}");
    assert!(!rendered.contains("secret"), "{rendered}");
}

// ---- capture decision -------------------------------------------------------------------------

#[test]
fn plain_text_is_captured() {
    assert_eq!(
        decide(&observation(Some("hello"), vec![])),
        CaptureDecision::Capture("hello".to_string())
    );
}

#[test]
fn non_text_clipboards_are_skipped() {
    assert_eq!(
        decide(&observation(None, vec![format("CF_BITMAP", None)])),
        CaptureDecision::Skip(SkipReason::NoText)
    );
}

#[test]
fn blank_and_oversized_text_is_skipped_with_a_reason() {
    let over = "a".repeat(MAX_ENTRY_BYTES + 1);
    let exact = "a".repeat(MAX_ENTRY_BYTES);
    assert_eq!(
        decide(&observation(Some("  \n "), vec![])),
        CaptureDecision::Skip(SkipReason::Empty)
    );
    assert_eq!(
        decide(&observation(Some(over.as_str()), vec![])),
        CaptureDecision::Skip(SkipReason::TooLarge)
    );
    assert!(matches!(
        decide(&observation(Some(exact.as_str()), vec![])),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn exclude_from_monitor_processing_blocks_capture_whatever_its_value() {
    for dword in [None, Some(0), Some(1)] {
        assert_eq!(
            decide(&observation(
                Some("password"),
                vec![format(
                    "ExcludeClipboardContentFromMonitorProcessing",
                    dword
                )]
            )),
            CaptureDecision::Skip(SkipReason::ExcludedFormat),
            "{dword:?}"
        );
    }
}

#[test]
fn clipboard_viewer_ignore_blocks_capture() {
    assert_eq!(
        decide(&observation(
            Some("password"),
            vec![format("Clipboard Viewer Ignore", None)]
        )),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
}

#[test]
fn can_include_in_clipboard_history_blocks_only_when_zero() {
    assert_eq!(
        decide(&observation(
            Some("secret"),
            vec![format("CanIncludeInClipboardHistory", Some(0))]
        )),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
    assert!(matches!(
        decide(&observation(
            Some("fine"),
            vec![format("CanIncludeInClipboardHistory", Some(1))]
        )),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn can_upload_to_cloud_clipboard_zero_blocks_capture() {
    assert_eq!(
        decide(&observation(
            Some("secret"),
            vec![format("CanUploadToCloudClipboard", Some(0))]
        )),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
}

#[test]
fn format_names_compare_ascii_case_insensitively() {
    assert_eq!(
        decide(&observation(
            Some("secret"),
            vec![format("excludeclipboardcontentfrommonitorprocessing", None)]
        )),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
    assert_eq!(
        decide(&observation(
            Some("secret"),
            vec![format("CLIPBOARD VIEWER IGNORE", None)]
        )),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
}

#[test]
fn an_excluded_format_wins_even_among_many_harmless_formats() {
    let formats = vec![
        format("CF_UNICODETEXT", None),
        format("HTML Format", None),
        format("Clipboard Viewer Ignore", None),
        format("Rich Text Format", None),
    ];
    assert_eq!(
        decide(&observation(Some("secret"), formats)),
        CaptureDecision::Skip(SkipReason::ExcludedFormat)
    );
}

#[test]
fn password_manager_format_list_is_documented_and_well_formed() {
    let list = crate::clipboard_history::PASSWORD_MANAGER_FORMATS;
    let mut seen = HashSet::new();
    for name in list {
        assert!(!name.is_empty() && name.is_ascii(), "{name:?}");
        assert!(seen.insert(name.to_ascii_lowercase()), "duplicate {name}");
    }
    for name in list {
        assert_eq!(
            decide(&observation(Some("pw"), vec![format(name, None)])),
            CaptureDecision::Skip(SkipReason::ExcludedFormat),
            "{name}"
        );
    }
}

#[test]
fn our_own_writes_are_never_captured_by_sequence_number() {
    let mut ledger = OwnWriteLedger::new();
    ledger.note_own_write(100);
    assert!(ledger.is_own(100));
    assert!(!ledger.is_own(101));
    assert_eq!(
        decide_capture(&observation(Some("copied by us"), vec![]), &ledger),
        CaptureDecision::Skip(SkipReason::OwnWrite)
    );
    let mut later = observation(Some("copied by the user"), vec![]);
    later.sequence = 101;
    assert!(matches!(
        decide_capture(&later, &ledger),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn a_clipboard_owned_by_the_shell_is_an_own_write_even_without_a_ledger_entry() {
    let mut obs = observation(Some("ours"), vec![]);
    obs.owner_is_self = true;
    assert_eq!(decide(&obs), CaptureDecision::Skip(SkipReason::OwnWrite));
}

#[test]
fn own_write_is_checked_before_exclusion_and_size() {
    let over = "a".repeat(MAX_ENTRY_BYTES + 1);
    let mut obs = observation(
        Some(over.as_str()),
        vec![format("Clipboard Viewer Ignore", None)],
    );
    obs.owner_is_self = true;
    assert_eq!(decide(&obs), CaptureDecision::Skip(SkipReason::OwnWrite));
}

#[test]
fn the_ledger_is_bounded_and_forgets_the_oldest_sequence() {
    let mut ledger = OwnWriteLedger::new();
    for sequence in 1..=100u32 {
        ledger.note_own_write(sequence);
    }
    assert!(ledger.is_own(100), "the newest writes are remembered");
    assert!(ledger.is_own(93));
    assert!(
        !ledger.is_own(1),
        "memory is bounded to a handful of sequences"
    );
}

#[test]
fn the_ledger_tolerates_sequence_number_wraparound_input() {
    let mut ledger = OwnWriteLedger::new();
    ledger.note_own_write(u32::MAX);
    ledger.note_own_write(0);
    assert!(ledger.is_own(u32::MAX));
    assert!(ledger.is_own(0));
}

#[test]
fn a_captured_decision_flows_into_history_and_a_skipped_one_never_does() {
    let mut history = enabled();
    for obs in [
        observation(Some("kept"), vec![]),
        observation(
            Some("dropped"),
            vec![format("Clipboard Viewer Ignore", None)],
        ),
    ] {
        if let CaptureDecision::Capture(text) = decide(&obs) {
            history.record(text).unwrap();
        }
    }
    let previews: Vec<String> = history
        .search("", 10)
        .into_iter()
        .map(|entry| entry.preview)
        .collect();
    assert_eq!(previews, ["kept"]);
}
