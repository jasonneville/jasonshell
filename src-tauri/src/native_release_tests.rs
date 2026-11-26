//! WIN-10 RED contract: bounded native release. Pure; never touches Win32.
//! Wire in `main.rs`: `#[cfg(test)] #[path = "native_release_tests.rs"] mod native_release_tests;`
//! Required API (crate::native_release):
//!   RELEASE_ATTEMPTS: u32 = 3
//!   enum ReleaseAttempt { Released, AlreadyGone, Failed(u32) }
//!   enum ReleaseOutcome { Released, AlreadyGone, GaveUp { attempts: u32, last_error: u32 } }
//!   fn release_bounded(attempt: impl FnMut() -> ReleaseAttempt, pause: impl FnMut()) -> ReleaseOutcome
//!   fn classify_release_error(code: u32) -> ReleaseAttempt
use crate::native_release::{
    classify_release_error, release_bounded, ReleaseAttempt, ReleaseOutcome, RELEASE_ATTEMPTS,
};

#[test]
fn attempt_budget_is_three() {
    assert_eq!(RELEASE_ATTEMPTS, 3);
}

#[test]
fn first_success_makes_one_attempt_and_never_pauses() {
    let (mut attempts, mut pauses) = (0, 0);
    let outcome = release_bounded(
        || {
            attempts += 1;
            ReleaseAttempt::Released
        },
        || pauses += 1,
    );
    assert_eq!(outcome, ReleaseOutcome::Released);
    assert_eq!((attempts, pauses), (1, 0));
}

#[test]
fn already_gone_stops_immediately() {
    let (mut attempts, mut pauses) = (0, 0);
    let outcome = release_bounded(
        || {
            attempts += 1;
            ReleaseAttempt::AlreadyGone
        },
        || pauses += 1,
    );
    assert_eq!(outcome, ReleaseOutcome::AlreadyGone);
    assert_eq!((attempts, pauses), (1, 0));
}

#[test]
fn always_failing_release_gives_up_after_exactly_three_attempts_with_two_pauses() {
    let mut log: Vec<&str> = Vec::new();
    let mut code = 0;
    let outcome = {
        let log_cell = std::cell::RefCell::new(&mut log);
        release_bounded(
            || {
                code += 1;
                log_cell.borrow_mut().push("attempt");
                ReleaseAttempt::Failed(1000 + code)
            },
            || log_cell.borrow_mut().push("pause"),
        )
    };
    // Pause only BETWEEN attempts: never before the first, never after the last.
    assert_eq!(log, ["attempt", "pause", "attempt", "pause", "attempt"]);
    assert_eq!(
        outcome,
        ReleaseOutcome::GaveUp {
            attempts: 3,
            last_error: 1003
        },
        "GaveUp carries the LAST error"
    );
}

#[test]
fn recovers_when_a_later_attempt_succeeds() {
    for succeed_on in [2_u32, 3] {
        let mut n = 0;
        let mut pauses = 0;
        let outcome = release_bounded(
            || {
                n += 1;
                if n == succeed_on {
                    ReleaseAttempt::Released
                } else {
                    ReleaseAttempt::Failed(5)
                }
            },
            || pauses += 1,
        );
        assert_eq!(outcome, ReleaseOutcome::Released, "succeed_on={succeed_on}");
        assert_eq!(n, succeed_on);
        assert_eq!(pauses, succeed_on - 1);
    }
}

#[test]
fn already_gone_on_a_retry_ends_without_giving_up() {
    let mut n = 0;
    let outcome = release_bounded(
        || {
            n += 1;
            if n == 1 {
                ReleaseAttempt::Failed(5)
            } else {
                ReleaseAttempt::AlreadyGone
            }
        },
        || {},
    );
    assert_eq!(outcome, ReleaseOutcome::AlreadyGone);
    assert_eq!(n, 2);
}

#[test]
fn classification_treats_handle_and_registration_errors_as_already_gone() {
    // ERROR_INVALID_HOOK_HANDLE, ERROR_HOTKEY_NOT_REGISTERED, ERROR_INVALID_WINDOW_HANDLE,
    // ERROR_CLASS_DOES_NOT_EXIST, ERROR_INVALID_PARAMETER, ERROR_INVALID_HANDLE.
    for code in [1404_u32, 1419, 1400, 1411, 87, 6] {
        assert!(
            matches!(classify_release_error(code), ReleaseAttempt::AlreadyGone),
            "code {code} must be AlreadyGone"
        );
    }
}

#[test]
fn classification_keeps_every_other_error_as_failed_with_its_code() {
    // 0 (no error reported), access denied, busy class (1412 CLASS_HAS_WINDOWS), arbitrary.
    for code in [0_u32, 5, 1412, 1408, 1459, 0xDEAD_BEEF] {
        match classify_release_error(code) {
            ReleaseAttempt::Failed(carried) => assert_eq!(carried, code),
            other => panic!("code {code} must stay Failed, got {other:?}"),
        }
    }
}
