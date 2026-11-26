//! Lane C (SEC-13/WIN-33): runtime-level delivery decision for a finished transcript.
//!
//! Wired at the bottom of `speech_runtime.rs` (the seam `publish_transcript` is private):
//!   `#[cfg(test)] #[path = "speech_runtime_paste_publish_sec_tests.rs"] mod paste_publish_sec_tests;`
//! Pure: no clipboard, window or process access.

use super::publish_transcript;
use crate::speech_clipboard::ClipboardFailure;
use std::cell::{Cell, RefCell};

#[test]
fn elevated_target_gets_plain_write_and_no_paste_back_with_elevated_code() {
    let written = RefCell::new(Vec::<String>::new());
    let pasted = Cell::new(0u32);
    let probed = Cell::new(0u32);

    let result = publish_transcript(
        "hello world",
        Some(7u32),
        |target| {
            assert_eq!(target, 7);
            probed.set(probed.get() + 1);
            true
        },
        |text| {
            written.borrow_mut().push(text.to_owned());
            Ok(())
        },
        |_| {
            pasted.set(pasted.get() + 1);
            Ok(())
        },
    );

    assert_eq!(result, Err(ClipboardFailure::PasteTargetElevated));
    assert_eq!(result.unwrap_err().code(), "paste-target-elevated");
    assert_eq!(probed.get(), 1, "integrity is probed exactly once");
    assert_eq!(
        *written.borrow(),
        vec!["hello world".to_owned()],
        "plain write, once, with the transcript"
    );
    assert_eq!(
        pasted.get(),
        0,
        "paste-back (exclusion write, restore, Ctrl+V) must not run"
    );
}

#[test]
fn elevated_target_with_failing_plain_write_reports_the_write_failure_not_elevated() {
    let result = publish_transcript(
        "x",
        Some(1u32),
        |_| true,
        |_| Err(ClipboardFailure::PublishRejected),
        |_| panic!("paste-back must not run for an elevated target"),
    );
    assert_eq!(result, Err(ClipboardFailure::PublishRejected));
}

#[test]
fn no_target_is_a_plain_write_only_without_probing() {
    let written = RefCell::new(Vec::<String>::new());
    let result = publish_transcript::<u32>(
        "copy only",
        None,
        |_| panic!("no target: integrity must not be probed"),
        |text| {
            written.borrow_mut().push(text.to_owned());
            Ok(())
        },
        |_| panic!("no target: paste-back must not run"),
    );
    assert_eq!(result, Ok(()));
    assert_eq!(*written.borrow(), vec!["copy only".to_owned()]);
}

#[test]
fn normal_target_runs_paste_back_only_with_that_target() {
    let pasted_into = Cell::new(None::<u32>);
    let result = publish_transcript(
        "paste me",
        Some(42u32),
        |_| false,
        |_| {
            panic!("normal target: plain write must not run (paste-back writes with exclusion formats)")
        },
        |target| {
            pasted_into.set(Some(target));
            Ok(())
        },
    );
    assert_eq!(result, Ok(()));
    assert_eq!(pasted_into.get(), Some(42));
}

#[test]
fn normal_target_propagates_the_paste_back_failure() {
    let result = publish_transcript(
        "x",
        Some(1u32),
        |_| false,
        |_| panic!("plain write must not run"),
        |_| Err(ClipboardFailure::PasteInputRejected),
    );
    assert_eq!(result, Err(ClipboardFailure::PasteInputRejected));
}
