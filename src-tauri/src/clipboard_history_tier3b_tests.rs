//! Tier 3 item 3 hardening tests for clipboard capture: DWORD permission semantics (fail closed), suppression of the
//! shell's own writes by owner process and by sequence number, and the shared ledger path used by the listener.
//!
//! Wired in `main.rs`:
//!   `#[cfg(test)] #[path = "clipboard_history_tier3b_tests.rs"] mod clipboard_history_tier3b_tests;`

use crate::clipboard_history::{
    decide_capture, note_own_write, offer, shared, CaptureDecision, ClipboardClearReason,
    ClipboardObservation, ObservedFormat, OwnWriteLedger, SkipReason, MAX_ENTRY_BYTES,
};
use std::sync::{Mutex, MutexGuard};

/// `shared()` and the shared ledger are process globals.
pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

pub(crate) struct SharedHistory(#[allow(dead_code)] MutexGuard<'static, ()>);

impl SharedHistory {
    pub(crate) fn enabled() -> Self {
        let guard = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut history = shared();
        history.clear(ClipboardClearReason::SessionLock);
        history.set_enabled(true);
        drop(history);
        Self(guard)
    }
}

impl Drop for SharedHistory {
    fn drop(&mut self) {
        shared().set_enabled(false);
    }
}

pub(crate) fn format(name: &str, dword: Option<u32>) -> ObservedFormat {
    ObservedFormat {
        name: name.to_string(),
        dword,
    }
}

pub(crate) fn observation(
    sequence: u32,
    text: &str,
    formats: Vec<ObservedFormat>,
) -> ClipboardObservation {
    ClipboardObservation {
        sequence,
        text: Some(text.to_string()),
        formats,
        owner_is_self: false,
    }
}

fn decide(obs: &ClipboardObservation) -> CaptureDecision {
    decide_capture(obs, &OwnWriteLedger::new())
}

pub(crate) fn excluded(obs: &ClipboardObservation) -> bool {
    decide(obs) == CaptureDecision::Skip(SkipReason::ExcludedFormat)
}

// ---- DWORD semantics --------------------------------------------------------------------------

#[test]
fn can_include_in_clipboard_history_needs_an_explicit_non_zero_value() {
    let with = |dword| observation(1, "t", vec![format("CanIncludeInClipboardHistory", dword)]);
    assert!(excluded(&with(Some(0))));
    assert!(
        excluded(&with(None)),
        "a permission format whose value could not be read fails closed"
    );
    for allowed in [1, 2, 0x80, u32::MAX] {
        assert_eq!(
            decide(&with(Some(allowed))),
            CaptureDecision::Capture("t".to_string()),
            "{allowed}"
        );
    }
}

#[test]
fn can_upload_to_cloud_clipboard_follows_the_same_rule_independently() {
    let with = |dword| observation(1, "t", vec![format("CanUploadToCloudClipboard", dword)]);
    assert!(excluded(&with(Some(0))));
    assert!(excluded(&with(None)));
    assert!(matches!(
        decide(&with(Some(1))),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn either_permission_denying_blocks_even_if_the_other_allows() {
    let allow_history_deny_cloud = observation(
        1,
        "t",
        vec![
            format("CanIncludeInClipboardHistory", Some(1)),
            format("CanUploadToCloudClipboard", Some(0)),
        ],
    );
    assert!(excluded(&allow_history_deny_cloud));
    let deny_history_allow_cloud = observation(
        1,
        "t",
        vec![
            format("CanIncludeInClipboardHistory", Some(0)),
            format("CanUploadToCloudClipboard", Some(1)),
        ],
    );
    assert!(excluded(&deny_history_allow_cloud));
    let both = observation(
        1,
        "t",
        vec![
            format("CanIncludeInClipboardHistory", Some(1)),
            format("CanUploadToCloudClipboard", Some(1)),
        ],
    );
    assert!(matches!(decide(&both), CaptureDecision::Capture(_)));
}

#[test]
fn presence_only_formats_exclude_regardless_of_any_value() {
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
    ] {
        for dword in [None, Some(0), Some(1), Some(u32::MAX)] {
            assert!(
                excluded(&observation(1, "t", vec![format(name, dword)])),
                "{name} {dword:?}"
            );
        }
    }
}

#[test]
fn a_permission_dword_never_unlocks_a_presence_only_exclusion() {
    let obs = observation(
        1,
        "t",
        vec![
            format("CanIncludeInClipboardHistory", Some(1)),
            format("Clipboard Viewer Ignore", None),
        ],
    );
    assert!(excluded(&obs));
}

#[test]
fn permission_format_names_compare_ascii_case_insensitively() {
    assert!(excluded(&observation(
        1,
        "t",
        vec![format("canincludeinclipboardhistory", Some(0))]
    )));
    assert!(matches!(
        decide(&observation(
            1,
            "t",
            vec![format("CANINCLUDEINCLIPBOARDHISTORY", Some(1))]
        )),
        CaptureDecision::Capture(_)
    ));
}

// ---- own writes: owner process and sequence ---------------------------------------------------

#[test]
fn a_clipboard_owned_by_the_shell_is_skipped_whatever_else_it_carries() {
    for formats in [vec![], vec![format("CF_UNICODETEXT", None)]] {
        let mut obs = observation(7, "ours", formats);
        obs.owner_is_self = true;
        assert_eq!(decide(&obs), CaptureDecision::Skip(SkipReason::OwnWrite));
    }
}

#[test]
fn an_own_sequence_is_skipped_even_when_the_owner_is_unknown() {
    let mut ledger = OwnWriteLedger::new();
    ledger.note_own_write(41);
    let obs = observation(41, "ours", vec![]);
    assert!(!obs.owner_is_self);
    assert_eq!(
        decide_capture(&obs, &ledger),
        CaptureDecision::Skip(SkipReason::OwnWrite)
    );
    assert!(matches!(
        decide_capture(&observation(42, "theirs", vec![]), &ledger),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn a_foreign_write_after_ours_is_captured_even_with_a_stale_owner_flag_false() {
    let mut ledger = OwnWriteLedger::new();
    ledger.note_own_write(10);
    assert!(matches!(
        decide_capture(&observation(11, "later", vec![]), &ledger),
        CaptureDecision::Capture(_)
    ));
}

#[test]
fn the_shared_ledger_suppresses_exactly_the_noted_sequence() {
    let _shared = SharedHistory::enabled();
    note_own_write(5_000_001);
    assert!(!offer(&observation(5_000_001, "copied by us", vec![])));
    assert_eq!(shared().len(), 0);
    assert!(offer(&observation(5_000_002, "copied by the user", vec![])));
    assert_eq!(shared().len(), 1);
    assert_eq!(shared().search("", 5)[0].preview, "copied by the user");
}

#[test]
fn an_excluded_or_oversized_observation_never_reaches_the_shared_history() {
    let _shared = SharedHistory::enabled();
    assert!(!offer(&observation(
        6_000_001,
        "secret",
        vec![format("ExcludeClipboardContentFromMonitorProcessing", None)]
    )));
    assert!(!offer(&observation(
        6_000_002,
        &"x".repeat(MAX_ENTRY_BYTES + 1),
        vec![]
    )));
    let mut ours = observation(6_000_003, "own", vec![]);
    ours.owner_is_self = true;
    assert!(!offer(&ours));
    assert_eq!(shared().len(), 0);
}

#[test]
fn nothing_is_kept_while_the_history_is_off() {
    let _shared = SharedHistory::enabled();
    shared().set_enabled(false);
    assert!(!offer(&observation(7_000_001, "ignored while off", vec![])));
    assert_eq!(shared().len(), 0);
}
