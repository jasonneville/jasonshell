//! Quick Commands declared inputs, D8: exact secret values are replaced with `[secret]` in streamed output, and
//! again in the history saved on exit. Pure; no Win32, no Tauri.
//!
//! Wired in `quick_commands.rs` as `#[cfg(test)] mod masking_tests;`.

use super::masking::{mask_history_entry, SecretMasker};
use crate::settings::{QuickCommandRunHistoryEntry, QuickCommandTranscriptEntry};

fn secrets(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn stream(masker: &mut SecretMasker, chunks: &[&str]) -> (Vec<String>, String) {
    let mut emitted = Vec::new();
    for chunk in chunks {
        emitted.push(masker.push(chunk));
    }
    let tail = masker.finish();
    let all = emitted
        .iter()
        .map(String::as_str)
        .chain([tail.as_str()])
        .collect::<String>();
    (emitted, all)
}

#[test]
fn a_secret_inside_one_chunk_is_replaced() {
    let mut masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let (_, all) = stream(&mut masker, &["echo s3cr3t-value done\n"]);
    assert_eq!(all, "echo [secret] done\n");
}

#[test]
fn a_secret_split_across_chunks_is_never_emitted_in_part() {
    let mut masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let (emitted, all) = stream(&mut masker, &["abc s3cr3", "t-va", "lue def"]);
    assert_eq!(all, "abc [secret] def");
    for (index, piece) in emitted.iter().enumerate() {
        assert!(
            !piece.contains("s3cr3"),
            "chunk {index} leaked a prefix: {piece:?}"
        );
    }
}

#[test]
fn byte_by_byte_streaming_masks_every_occurrence() {
    let text = "x s3cr3t-value y s3cr3t-value z";
    let chunks: Vec<String> = text.chars().map(|c| c.to_string()).collect();
    let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
    let mut masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let (emitted, all) = stream(&mut masker, &refs);
    assert_eq!(all, "x [secret] y [secret] z");
    assert!(emitted.iter().all(|piece| !piece.contains("s3c")));
}

#[test]
fn text_that_cannot_start_a_secret_is_not_held_back() {
    let mut masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    assert_eq!(masker.push("hello world\n"), "hello world\n");
    assert_eq!(masker.finish(), "");
}

#[test]
fn a_partial_secret_left_at_end_of_stream_is_flushed_unchanged() {
    let mut masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let (_, all) = stream(&mut masker, &["tail s3cr3"]);
    assert_eq!(all, "tail s3cr3");
}

#[test]
fn values_under_four_characters_are_not_masked() {
    let mut masker = SecretMasker::new(&secrets(&["abc", "abcd"]));
    let (_, all) = stream(&mut masker, &["abc abcd abc"]);
    assert_eq!(all, "abc [secret] abc");
}

#[test]
fn no_secrets_means_a_transparent_masker() {
    let mut masker = SecretMasker::new(&[]);
    assert_eq!(masker.push("anything s3cr3t"), "anything s3cr3t");
    assert_eq!(masker.finish(), "");
    assert_eq!(masker.mask("anything"), "anything");
}

#[test]
fn several_secrets_and_the_longest_match_win() {
    let mut masker = SecretMasker::new(&secrets(&[
        "alpha-secret",
        "beta-secret",
        "token-1",
        "token-12345",
    ]));
    let (_, all) = stream(
        &mut masker,
        &["a=alpha-secret b=beta-secret t=token-12345 u=token-1"],
    );
    assert_eq!(all, "a=[secret] b=[secret] t=[secret] u=[secret]");
}

#[test]
fn matching_is_literal_and_unicode_safe() {
    let mut masker = SecretMasker::new(&secrets(&["p.*+?[a]\u{e9}\u{1F600}x"]));
    let (_, all) = stream(
        &mut masker,
        &["pre p.*+?[a]\u{e9}", "\u{1F600}x post pXXXXX"],
    );
    assert_eq!(all, "pre [secret] post pXXXXX");
}

#[test]
fn stateless_mask_replaces_whole_occurrences_for_saved_text() {
    let masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    assert_eq!(
        masker.mask("a s3cr3t-value b s3cr3t-value"),
        "a [secret] b [secret]"
    );
    assert_eq!(masker.mask("s3cr3t"), "s3cr3t");
}

fn history(stdout: &str, stderr: &str, bodies: &[&str]) -> QuickCommandRunHistoryEntry {
    QuickCommandRunHistoryEntry {
        run_id: "run-1".into(),
        command_id: "release".into(),
        started_at_epoch_ms: 1,
        started_at_filetime_100ns: 0,
        finished_at_epoch_ms: 2,
        process_id: 7,
        exit_code: Some(0),
        stdout: stdout.into(),
        stderr: stderr.into(),
        transcript: bodies
            .iter()
            .enumerate()
            .map(|(index, body)| QuickCommandTranscriptEntry {
                kind: "stdout".into(),
                body: (*body).into(),
                request_id: None,
                prompt: Some(format!("prompt {body}")),
                secret: false,
                max_length: None,
                redacted: false,
                sequence: index as u64,
                at_epoch_ms: 1,
                pending: false,
            })
            .collect(),
        stdout_truncated: false,
        stderr_truncated: false,
        running: false,
    }
}

#[test]
fn saved_history_is_masked_again_in_stdout_stderr_and_transcript() {
    let masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let saved = mask_history_entry(
        history(
            "out s3cr3t-value",
            "err s3cr3t-value",
            &["line s3cr3t-value", "clean"],
        ),
        &masker,
    );
    assert_eq!(saved.stdout, "out [secret]");
    assert_eq!(saved.stderr, "err [secret]");
    assert_eq!(saved.transcript[0].body, "line [secret]");
    assert_eq!(
        saved.transcript[0].prompt.as_deref(),
        Some("prompt line [secret]")
    );
    assert_eq!(saved.transcript[1].body, "clean");
    assert_eq!(saved.run_id, "run-1");
    assert_eq!(saved.exit_code, Some(0));
    assert!(!format!("{saved:?}").contains("s3cr3t-value"));
}

#[test]
fn history_without_secrets_is_returned_unchanged() {
    let masker = SecretMasker::new(&[]);
    let original = history("out", "err", &["a"]);
    assert_eq!(mask_history_entry(original.clone(), &masker), original);
}

#[test]
fn output_truncated_through_an_echoed_secret_keeps_no_prefix_of_it_in_history() {
    let masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    for cut in ["s3cr", "s3cr3t", "s3cr3t-valu"] {
        let mut entry = history(&format!("echo {cut}"), &format!("err {cut}"), &[]);
        entry.stdout_truncated = true;
        entry.stderr_truncated = true;
        let saved = mask_history_entry(entry, &masker);
        assert_eq!(saved.stdout, "echo [secret]", "cut {cut}");
        assert_eq!(saved.stderr, "err [secret]", "cut {cut}");
    }
    // A prefix shorter than four characters is not worth hiding.
    let mut short = history("echo s3c", "", &[]);
    short.stdout_truncated = true;
    assert_eq!(mask_history_entry(short, &masker).stdout, "echo s3c");
}

#[test]
fn a_partial_prefix_at_the_end_of_untruncated_history_is_ordinary_text() {
    let masker = SecretMasker::new(&secrets(&["s3cr3t-value"]));
    let saved = mask_history_entry(history("echo s3cr", "", &[]), &masker);
    assert_eq!(saved.stdout, "echo s3cr");
}
