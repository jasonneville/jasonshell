//! WIN-12 RED contract: pure Escape-hotkey wanted policy.
//! Required API: crate::snipping::escape::escape_hotkey_wanted(selection_generation: u64,
//!   foreground: crate::foreground_privilege::ForegroundPrivilege) -> bool
//! Wanted ONLY for a live selection generation (non-zero) with a Higher foreground.
//! (Routing/idempotence of the WM_HOTKEY Escape path is covered by the runtime fixture
//! tests/fixtures/snipping_escape_events.rs, `snip_runtime_escape_hotkey_*`.)
use crate::foreground_privilege::ForegroundPrivilege as P;
use crate::snipping::escape::escape_hotkey_wanted;

#[test]
fn wanted_only_when_selecting_and_foreground_is_higher() {
    assert!(escape_hotkey_wanted(1, P::Higher));
    assert!(escape_hotkey_wanted(u64::MAX, P::Higher));
}

#[test]
fn never_wanted_without_a_selection_generation() {
    for fg in [P::Same, P::Higher, P::Unknown] {
        assert!(!escape_hotkey_wanted(0, fg), "generation 0 with {fg:?}");
    }
}

#[test]
fn never_wanted_for_same_or_unknown_foreground() {
    // Same: the LL hook already sees Escape. Unknown: do not steal Escape on a guess.
    assert!(!escape_hotkey_wanted(7, P::Same));
    assert!(!escape_hotkey_wanted(7, P::Unknown));
}

#[path = "snipping_escape_policy_tests.rs"]
mod policy;
