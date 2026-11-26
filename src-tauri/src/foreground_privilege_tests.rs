//! WIN-11/12 RED contract: pure foreground integrity comparison. Never opens a process.
//! Required API (crate::foreground_privilege, windows-only module is fine for Win32 parts,
//! the pure core must compile on every cfg this test compiles under):
//!   #[derive(Clone, Copy, Debug, PartialEq, Eq)] enum ForegroundPrivilege { Same, Higher, Unknown }
//!   #[derive(Clone, Copy, Debug, PartialEq, Eq)] enum TargetIntegrity { Own, Rid(u32), AccessDenied, NoForeground, Error }
//!   fn compare(own_rid: Option<u32>, target: TargetIntegrity) -> ForegroundPrivilege
//!   fn foreground_privilege() -> ForegroundPrivilege      (Win32 shell, not unit-tested here)
use crate::foreground_privilege::{compare, ForegroundPrivilege as P, TargetIntegrity as T};

const MEDIUM: u32 = 0x2000;
const HIGH: u32 = 0x3000;
const SYSTEM: u32 = 0x4000;
const LOW: u32 = 0x1000;

#[test]
fn own_process_is_same_even_when_own_integrity_is_unreadable() {
    assert_eq!(compare(Some(MEDIUM), T::Own), P::Same);
    assert_eq!(compare(None, T::Own), P::Same);
}

#[test]
fn strictly_greater_integrity_is_higher() {
    assert_eq!(compare(Some(MEDIUM), T::Rid(HIGH)), P::Higher);
    assert_eq!(compare(Some(MEDIUM), T::Rid(SYSTEM)), P::Higher);
    assert_eq!(compare(Some(LOW), T::Rid(MEDIUM)), P::Higher);
    assert_eq!(compare(Some(HIGH), T::Rid(SYSTEM)), P::Higher);
}

#[test]
fn equal_or_lower_integrity_is_same_never_higher() {
    assert_eq!(compare(Some(MEDIUM), T::Rid(MEDIUM)), P::Same);
    assert_eq!(compare(Some(HIGH), T::Rid(HIGH)), P::Same);
    // Lower-integrity foreground (e.g. sandboxed browser) cannot block our hook.
    assert_eq!(compare(Some(HIGH), T::Rid(MEDIUM)), P::Same);
    assert_eq!(compare(Some(MEDIUM), T::Rid(LOW)), P::Same);
}

#[test]
fn access_denied_on_a_foreign_process_means_higher() {
    assert_eq!(compare(Some(MEDIUM), T::AccessDenied), P::Higher);
    assert_eq!(compare(Some(HIGH), T::AccessDenied), P::Higher);
    assert_eq!(compare(None, T::AccessDenied), P::Higher);
}

#[test]
fn no_foreground_or_other_error_is_unknown() {
    assert_eq!(compare(Some(MEDIUM), T::NoForeground), P::Unknown);
    assert_eq!(compare(Some(MEDIUM), T::Error), P::Unknown);
    assert_eq!(compare(None, T::NoForeground), P::Unknown);
    assert_eq!(compare(None, T::Error), P::Unknown);
}

#[test]
fn unreadable_own_integrity_with_readable_target_is_unknown_not_a_guess() {
    assert_eq!(compare(None, T::Rid(HIGH)), P::Unknown);
    assert_eq!(compare(None, T::Rid(LOW)), P::Unknown);
}
