//! Quick Commands declared inputs: runtime OSC 777 prompt ordering against a stream's held masker tail, driven
//! through the stdout/stderr marker path over the real run table, without a process or an AppHandle.
//!
//! Wire in `quick_commands.rs`: `#[cfg(all(test, windows))] mod live_masking_marker_tests;`
//! Seam required from production (the AppHandle-free, locked half of `handle_marker`):
//!   `fn apply_marker(run_id: &str, is_stdout: bool, marker: QuickCommandInputMarker)
//!        -> Option<(Option<QuickCommandRunUpdatedPayload>, QuickCommandRunUpdatedPayload)>`
//! It releases ONLY the marker's own stream's held tail (first element, as its own transcript entry), then records
//! the prompt entry (second element). `handle_marker` wraps it and emits both payloads after dropping the lock.

use super::masking::SecretMasker;
use super::{
    append_running_output, apply_marker, flush_masked_tail, runs, AnsiCarry,
    QuickCommandInputMarker, QuickCommandJobHandle, QuickCommandRunState,
    QuickCommandRunUpdatedPayload,
};
use crate::sync_ext::LockExt;
use std::collections::VecDeque;
use std::sync::Arc;
use windows::Win32::Foundation::HANDLE;

const SECRET: &str = "s3cr3t-value";

fn insert(run_id: &str, secrets: &[&str]) {
    let secrets: Vec<String> = secrets.iter().map(|value| value.to_string()).collect();
    let state = QuickCommandRunState {
        command_id: "release".into(),
        run_id: run_id.into(),
        process_id: 1,
        started_at_epoch_ms: 1,
        started_at_filetime_100ns: 1,
        stdin: None,
        running: true,
        stopping: false,
        pending: None,
        transcript: VecDeque::new(),
        stdout: Vec::new(),
        stderr: Vec::new(),
        stdout_carry: AnsiCarry::default(),
        stderr_carry: AnsiCarry::default(),
        stdout_masker: SecretMasker::new(&secrets),
        stderr_masker: SecretMasker::new(&secrets),
        stdout_truncated: false,
        stderr_truncated: false,
        finished_at_epoch_ms: None,
        exit_code: None,
        job: Arc::new(QuickCommandJobHandle(HANDLE(std::ptr::null_mut()))),
    };
    runs().lock_or_recover().insert(run_id.into(), state);
}

fn remove(run_id: &str) -> QuickCommandRunState {
    runs()
        .lock_or_recover()
        .remove(run_id)
        .expect("run present")
}

fn marker(
    run_id: &str,
    is_stdout: bool,
) -> (
    Option<QuickCommandRunUpdatedPayload>,
    QuickCommandRunUpdatedPayload,
) {
    let marker: QuickCommandInputMarker = serde_json::from_str(
        r#"{"version":1,"requestId":"req-1","prompt":"Name?","kind":"text","secret":false,"maxLength":64}"#,
    )
    .expect("marker");
    apply_marker(run_id, is_stdout, marker).expect("prompt recorded")
}

#[test]
fn a_held_output_tail_is_released_before_a_prompt_entry_so_transcript_order_is_output_then_prompt()
{
    let run_id = "live-marker-order";
    insert(run_id, &[SECRET]);
    let visible = append_running_output(run_id, true, b"loading s3cr").expect("visible part");
    assert_eq!(visible.body, "loading ");
    let (released, prompt) = marker(run_id, true);
    assert_eq!(released.expect("the held tail is emitted too").body, "s3cr");
    assert_eq!(prompt.kind, "text");
    let run = remove(run_id);
    let order: Vec<(&str, &str)> = run
        .transcript
        .iter()
        .map(|entry| (entry.kind.as_str(), entry.body.as_str()))
        .collect();
    assert_eq!(
        order,
        vec![
            ("stdout", "loading "),
            ("stdout", "s3cr"),
            ("text", "Name?")
        ],
        "the held tail must come out before the prompt"
    );
    assert_eq!(run.stdout, b"loading s3cr");
    let sequences: Vec<u64> = run.transcript.iter().map(|entry| entry.sequence).collect();
    assert!(
        sequences.windows(2).all(|pair| pair[0] < pair[1]),
        "{sequences:?}"
    );
}

#[test]
fn a_complete_secret_held_for_a_longer_one_is_masked_before_the_prompt_entry() {
    let run_id = "live-marker-order-complete";
    insert(run_id, &["token-1", "token-12345"]);
    append_running_output(run_id, true, b"x token-1");
    let (released, _prompt) = marker(run_id, true);
    assert_eq!(released.expect("masked tail is emitted").body, "[secret]");
    let run = remove(run_id);
    let bodies: Vec<&str> = run
        .transcript
        .iter()
        .map(|entry| entry.body.as_str())
        .collect();
    assert_eq!(bodies, vec!["x ", "[secret]", "Name?"]);
}

#[test]
fn a_prompt_with_nothing_held_adds_only_the_prompt_entry() {
    let run_id = "live-marker-none";
    insert(run_id, &[SECRET]);
    append_running_output(run_id, true, b"plain\n");
    let (released, _prompt) = marker(run_id, true);
    assert!(released.is_none());
    let run = remove(run_id);
    let kinds: Vec<&str> = run
        .transcript
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect();
    assert_eq!(kinds, vec!["stdout", "text"]);
}

#[test]
fn a_stderr_marker_releases_only_stderrs_tail_and_never_splits_a_secret_held_on_stdout() {
    let run_id = "live-marker-stderr";
    insert(run_id, &[SECRET]);
    let mut payloads = vec![append_running_output(run_id, true, b"out s3cr")];
    let (released, _prompt) = marker(run_id, false);
    assert!(
        released.is_none(),
        "nothing is held on stderr, and stdout is not its to release"
    );
    payloads.push(append_running_output(run_id, true, b"3t-value\n"));
    payloads.push(flush_masked_tail(run_id, true));
    let run = remove(run_id);
    for entry in &run.transcript {
        assert!(
            !entry.body.contains("s3cr"),
            "split secret in transcript: {:?}",
            entry.body
        );
    }
    let joined: String = payloads
        .iter()
        .flatten()
        .map(|payload| payload.body.as_str())
        .collect();
    assert!(joined.contains("[secret]"), "{joined:?}");
    assert!(!joined.contains("s3cr"), "{joined:?}");
}
