//! SB-03 lock behaviour: try-lock "SDK busy" bound and poison recovery.
//! These tests hold/poison the process-global EVERYTHING_SDK_LOCK, so they serialise on the shared
//! `SDK_TEST_GUARD` (also taken by `sdk_access_lock_serializes_overlapping_queries`).

use super::*;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use super::SDK_TEST_GUARD as LOCK_TEST_GUARD;

/// Unguarded tests that drive the real Everything runtime can hold the lock past the busy wait; a success
/// assertion must retry on busy (bounded) so it only fails on a real defect.
fn access_retrying_on_busy(value: i32) -> Result<i32, EverythingSdkError> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match with_serialized_sdk_access(|| Ok(value)) {
            Err(EverythingSdkError::QueryFailed(message))
                if message.contains(SDK_BUSY_MARKER) && Instant::now() < deadline => {}
            other => return other,
        }
    }
}

#[test]
fn held_sdk_lock_yields_bounded_busy_error_then_recovers() {
    let _serial = LOCK_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let (held_tx, held_rx) = channel::<()>();
    let (release_tx, release_rx) = channel::<()>();
    let holder = thread::spawn(move || {
        let _guard = EVERYTHING_SDK_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        held_tx.send(()).unwrap();
        let _ = release_rx.recv();
    });
    held_rx.recv().unwrap();

    let started = Instant::now();
    let result = with_serialized_sdk_access(|| Ok(()));
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(350),
        "busy path not bounded: {elapsed:?}"
    );
    match result {
        Err(EverythingSdkError::QueryFailed(message)) => {
            assert!(
                message.to_lowercase().contains("busy"),
                "message: {message}"
            )
        }
        other => panic!("expected SDK busy error, got {other:?}"),
    }

    release_tx.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(access_retrying_on_busy(7), Ok(7));
}

#[test]
fn poisoned_sdk_lock_recovers_instead_of_failing_forever() {
    let _serial = LOCK_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let poisoner = thread::spawn(|| {
        let _guard = EVERYTHING_SDK_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        panic!("poison the SDK lock (test-induced)");
    });
    assert!(poisoner.join().is_err());
    assert!(EVERYTHING_SDK_LOCK.is_poisoned());

    let first = access_retrying_on_busy(1);
    let second = access_retrying_on_busy(2);
    EVERYTHING_SDK_LOCK.clear_poison(); // hygiene for other tests regardless of outcome

    assert_eq!(
        first,
        Ok(1),
        "poisoned lock must be recovered, not reported as failure"
    );
    assert_eq!(second, Ok(2));
}
