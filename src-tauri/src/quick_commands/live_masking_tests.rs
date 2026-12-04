//! Quick Commands declared inputs: live masking and remember wiring over the real run table (`RUNS`), without a
//! process or an AppHandle. Models the existing `append_running_output_*` tests.
//!
//! Wired in `quick_commands.rs` as `#[cfg(all(test, windows))] mod live_masking_tests;`.
//! Guard property: with the `masker.push` call in `append_running_output` (or the `finish` call in
//! `flush_masked_tail`, or the prompt masking in `emit_run_updated_from_transcript`) removed, the matching test
//! below fails because the secret appears verbatim in the payload, `run.stdout` or the transcript.

use super::masking::SecretMasker;
use super::{
    append_running_output, emit_run_updated_from_transcript, flush_masked_tail, inputs, runs,
    text_values_from_env, AnsiCarry, PreparedLaunch, QuickCommandJobHandle, QuickCommandRunState,
    QuickCommandRunUpdatedPayload, QuickCommandSpawnPlan,
};
use crate::settings::{QuickCommandEntry, QuickCommandInput, QuickCommandMode};
use crate::sync_ext::LockExt;
use std::collections::VecDeque;
use std::sync::Arc;
use windows::Win32::Foundation::HANDLE;

const SECRET: &str = "s3cr3t-value";

fn run_state(run_id: &str, secrets: &[&str]) -> QuickCommandRunState {
    let secrets: Vec<String> = secrets.iter().map(|value| value.to_string()).collect();
    QuickCommandRunState {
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
    }
}

fn insert(run_id: &str, secrets: &[&str]) {
    runs()
        .lock_or_recover()
        .insert(run_id.into(), run_state(run_id, secrets));
}

fn remove(run_id: &str) -> QuickCommandRunState {
    runs()
        .lock_or_recover()
        .remove(run_id)
        .expect("run present")
}

fn bodies(payloads: &[Option<QuickCommandRunUpdatedPayload>]) -> Vec<String> {
    payloads
        .iter()
        .flatten()
        .map(|payload| payload.body.clone())
        .collect()
}

#[test]
fn a_secret_split_across_chunks_with_an_sgr_sequence_inside_never_reaches_state_or_payloads() {
    let run_id = "live-mask-split-sgr";
    insert(run_id, &[SECRET]);
    let mut payloads = Vec::new();
    for chunk in [
        &b"out s3cr"[..],
        &b"\x1b[1"[..],
        &b"m3t-va"[..],
        &b"lue done\n"[..],
    ] {
        payloads.push(append_running_output(run_id, true, chunk));
    }
    payloads.push(flush_masked_tail(run_id, true));
    let emitted = bodies(&payloads);
    assert_eq!(emitted.concat(), "out [secret] done\n");
    for body in &emitted {
        assert!(!body.contains("s3cr"), "payload leaked a prefix: {body:?}");
    }
    let run = remove(run_id);
    let stdout = String::from_utf8(run.stdout.clone()).unwrap();
    assert_eq!(stdout, "out [secret] done\n");
    for entry in &run.transcript {
        assert!(
            !entry.body.contains("s3cr"),
            "transcript leaked: {:?}",
            entry.body
        );
    }
}

#[test]
fn stderr_is_masked_independently_of_stdout() {
    let run_id = "live-mask-stderr";
    insert(run_id, &[SECRET]);
    let first = append_running_output(run_id, false, b"err s3cr3t-");
    let second = append_running_output(run_id, false, b"value!");
    let tail = flush_masked_tail(run_id, false);
    assert_eq!(bodies(&[first, second, tail]).concat(), "err [secret]!");
    let run = remove(run_id);
    assert!(run.stdout.is_empty());
    assert_eq!(String::from_utf8(run.stderr).unwrap(), "err [secret]!");
}

#[test]
fn a_trailing_partial_prefix_is_flushed_unchanged_while_running_and_dropped_after() {
    let run_id = "live-mask-tail-running";
    insert(run_id, &[SECRET]);
    let held = append_running_output(run_id, true, b"tail s3cr").expect("visible part");
    assert_eq!(held.body, "tail ");
    let flushed = flush_masked_tail(run_id, true).expect("the partial is plain text now");
    assert_eq!(flushed.body, "s3cr");
    assert_eq!(remove(run_id).stdout, b"tail s3cr");

    let stopped = "live-mask-tail-stopped";
    insert(stopped, &[SECRET]);
    append_running_output(stopped, true, b"tail s3cr");
    runs().lock_or_recover().get_mut(stopped).unwrap().running = false;
    assert!(flush_masked_tail(stopped, true).is_none());
    assert_eq!(remove(stopped).stdout, b"tail ");
}

#[test]
fn a_complete_secret_held_back_for_a_longer_one_is_masked_by_the_flush() {
    let run_id = "live-mask-shared-prefix";
    insert(run_id, &["token-1", "token-12345"]);
    let first = append_running_output(run_id, true, b"x token-1").expect("visible part");
    assert_eq!(first.body, "x ");
    let flushed = flush_masked_tail(run_id, true).expect("masked tail");
    assert_eq!(flushed.body, "[secret]");
    assert_eq!(remove(run_id).stdout, b"x [secret]");
}

#[test]
fn a_run_without_secrets_is_untouched_by_the_masking_wiring() {
    let run_id = "live-mask-none";
    insert(run_id, &[]);
    let payload = append_running_output(run_id, true, b"s3cr3t-value stays").expect("payload");
    assert_eq!(payload.body, "s3cr3t-value stays");
    assert!(flush_masked_tail(run_id, true).is_none());
    remove(run_id);
}

#[test]
fn a_runtime_prompt_containing_a_secret_is_masked_in_payload_and_transcript() {
    let run_id = "live-mask-prompt";
    insert(run_id, &[SECRET]);
    let payload = {
        let mut runs = runs().lock_or_recover();
        let run = runs.get_mut(run_id).unwrap();
        emit_run_updated_from_transcript(
            run,
            run_id,
            1,
            "text",
            Some("req-1".into()),
            Some(64),
            "Enter s3cr3t-value".into(),
            Some("Token is s3cr3t-value?".into()),
            false,
            false,
            true,
        )
    };
    assert_eq!(payload.body, "Enter [secret]");
    assert_eq!(payload.prompt.as_deref(), Some("Token is [secret]?"));
    let run = remove(run_id);
    let entry = run.transcript.back().expect("prompt entry");
    assert_eq!(entry.body, "Enter [secret]");
    assert_eq!(entry.prompt.as_deref(), Some("Token is [secret]?"));
}

/// What `send_quick_command_input` or a stderr marker does to a run from another thread: records a transcript
/// entry through `emit_run_updated_from_transcript` without being the stdout reader.
fn foreign_entry(run_id: &str) -> QuickCommandRunUpdatedPayload {
    let mut runs = runs().lock_or_recover();
    let run = runs.get_mut(run_id).unwrap();
    emit_run_updated_from_transcript(
        run,
        run_id,
        1,
        "input-submitted",
        Some("req-9".into()),
        None,
        "[redacted]".into(),
        None,
        false,
        true,
        false,
    )
}

#[test]
fn a_foreign_transcript_entry_never_splits_a_secret_held_by_the_stdout_masker() {
    let run_id = "live-mask-foreign";
    insert(run_id, &[SECRET]);
    let mut payloads = vec![append_running_output(run_id, true, b"out s3cr")];
    foreign_entry(run_id);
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
    let joined = bodies(&payloads).concat();
    assert!(joined.contains("[secret]"), "{joined:?}");
    assert!(!joined.contains("s3cr"), "{joined:?}");
    assert!(!String::from_utf8(run.stdout).unwrap().contains("s3cr"));
}

fn release_entry() -> QuickCommandEntry {
    QuickCommandEntry {
        id: "release".into(),
        label: "Release".into(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: Vec::new(),
        commands: vec!["echo {tag}".into()],
        cwd: None,
        artifact_location: None,
        inputs: vec![
            QuickCommandInput::Text {
                name: "tag".into(),
                label: "Tag".into(),
                required: true,
                max_length: None,
                default: None,
            },
            QuickCommandInput::Secret {
                name: "token".into(),
                label: "Token".into(),
                required: true,
                max_length: None,
                env: Some("GH_TOKEN".into()),
            },
        ],
    }
}

#[test]
fn text_values_from_env_returns_only_text_names_and_values() {
    let prepared = PreparedLaunch {
        plan: QuickCommandSpawnPlan {
            label: "Release".into(),
            executable: "pwsh.exe".into(),
            args: Vec::new(),
            cwd: None,
        },
        env: vec![
            inputs::RenderedEnv {
                name: "JS_INPUT_TAG".into(),
                value: zeroize::Zeroizing::new("v1.2.0".to_string()),
                secret: false,
            },
            inputs::RenderedEnv {
                name: "GH_TOKEN".into(),
                value: zeroize::Zeroizing::new("ghp_NeverRemembered".to_string()),
                secret: true,
            },
        ],
    };
    let values = text_values_from_env(&release_entry(), &prepared.env);
    assert_eq!(values.len(), 1);
    assert_eq!(values.get("tag").map(String::as_str), Some("v1.2.0"));
    assert!(values.values().all(|value| !value.contains("ghp_")));
}
