//! Tier 3 item 4 verification: dictation and voice command mode exclude each other, and a finished command ends as
//! `CommandDone` without leaking into history.
//!
//! Wired at the bottom of `speech_runtime.rs` (private state is used):
//!   `#[cfg(test)] #[path = "speech_runtime_voice_tier3_tests.rs"] mod voice_tier3_tests;`
//! No window, audio or model: only the runtime state, the controller and the voice machine under the one lock.

use super::*;
use crate::speech::{
    SpeechController, SpeechHotkeyActivation, SpeechSessionNonce, SpeechStatusKind,
};
use crate::voice_command::{ToggleOutcome, VoiceFeedback, VoiceState};
use std::time::{Duration, Instant};

fn state() -> SpeechRuntimeState {
    SpeechRuntimeState::default()
}

fn start_command_mode(state: &SpeechRuntimeState) {
    let mut inner = state.inner.lock().unwrap();
    assert!(matches!(
        inner.voice.toggle(Instant::now(), false),
        ToggleOutcome::StartCapture { .. }
    ));
}

#[test]
fn an_idle_runtime_has_no_busy_event_and_dictation_may_prepare() {
    let state = state();
    assert!(state.command_mode_busy_event().is_none());
    assert!(matches!(
        state.prepare_speech_paste_target(),
        Some(SpeechHotkeyActivation::Start { .. })
    ));
}

#[test]
fn while_command_mode_listens_dictation_is_refused_without_inventing_a_session() {
    let state = state();
    start_command_mode(&state);
    assert!(
        state.prepare_speech_paste_target().is_none(),
        "the dictation hotkey must not start, stop or replace a command capture"
    );
    // Before the capture exists there is no session nonce. Whether the indicator gets an idle-status event or
    // nothing is a presentation choice; what must hold is that no event invents a session or an error.
    if let Some(event) = state.command_mode_busy_event() {
        assert_eq!(event.command, Some(VoiceFeedback::Busy));
        assert_eq!(event.nonce, None);
        assert!(event.error.is_none());
    }
    // The refusal changed nothing: command mode is still listening.
    assert!(matches!(
        state.inner.lock().unwrap().voice.state(),
        VoiceState::Listening { .. }
    ));
}

#[test]
fn the_busy_event_mirrors_the_current_status_instead_of_inventing_one() {
    let state = state();
    {
        let mut inner = state.inner.lock().unwrap();
        let recording = inner.controller.start(Duration::from_secs(1)).unwrap();
        assert_eq!(recording.status, SpeechStatusKind::Recording);
        assert!(matches!(
            inner.voice.toggle(Instant::now(), false),
            ToggleOutcome::StartCapture { .. }
        ));
    }
    let event = state.command_mode_busy_event().unwrap();
    assert_eq!(event.status, SpeechStatusKind::Recording);
    assert_eq!(event.nonce, Some(SpeechSessionNonce(1)));
    assert_eq!(event.command, Some(VoiceFeedback::Busy));
}

#[test]
fn command_mode_refuses_to_start_while_dictation_is_recording() {
    let state = state();
    let mut inner = state.inner.lock().unwrap();
    inner.controller.start(Duration::from_secs(1)).unwrap();
    let dictation_busy = inner.controller.status().status != SpeechStatusKind::Idle;
    assert!(dictation_busy);
    assert_eq!(
        inner.voice.toggle(Instant::now(), dictation_busy),
        ToggleOutcome::RefusedBusy
    );
    assert_eq!(inner.voice.state(), VoiceState::Idle);
}

#[test]
fn dictation_works_again_once_command_mode_has_ended() {
    let state = state();
    start_command_mode(&state);
    assert!(state.prepare_speech_paste_target().is_none());
    state.inner.lock().unwrap().voice.fail();
    assert!(state.command_mode_busy_event().is_none());
    assert!(matches!(
        state.prepare_speech_paste_target(),
        Some(SpeechHotkeyActivation::Start { .. })
    ));
}

#[test]
fn a_cancelled_command_session_frees_dictation_at_once() {
    let state = state();
    start_command_mode(&state);
    assert!(state.inner.lock().unwrap().voice.cancel());
    assert!(state.command_mode_busy_event().is_none());
}

// ---------------------------------------------------------------- the controller's command terminal state

fn transcribing(controller: &mut SpeechController) -> SpeechSessionNonce {
    let nonce = controller
        .start(Duration::from_secs(1))
        .unwrap()
        .nonce
        .unwrap();
    controller.stop(nonce, Duration::from_secs(2)).unwrap();
    nonce
}

#[test]
fn a_finished_command_ends_as_command_done_with_its_feedback_and_then_resets_to_idle() {
    let mut controller = SpeechController::default();
    let nonce = transcribing(&mut controller);
    let event = controller
        .complete_command(
            nonce,
            Duration::from_secs(3),
            VoiceFeedback::Ran {
                label: "Run Build".into(),
            },
        )
        .expect("completes the session it belongs to");
    assert_eq!(event.status, SpeechStatusKind::CommandDone);
    assert_eq!(event.nonce, Some(nonce));
    assert_eq!(
        event.command,
        Some(VoiceFeedback::Ran {
            label: "Run Build".into()
        })
    );
    let idle = controller.reset(nonce).expect("terminal state resets");
    assert_eq!(idle.status, SpeechStatusKind::Idle);
    assert_eq!(controller.status().status, SpeechStatusKind::Idle);
}

#[test]
fn a_stale_command_completion_cannot_end_a_newer_session() {
    let mut controller = SpeechController::default();
    let old = transcribing(&mut controller);
    controller.complete_command(old, Duration::from_secs(3), VoiceFeedback::NoMatch);
    controller.reset(old);
    let newer = transcribing(&mut controller);
    assert_ne!(old, newer);
    assert!(controller
        .complete_command(old, Duration::from_secs(5), VoiceFeedback::Error)
        .is_none());
    assert_eq!(controller.status().status, SpeechStatusKind::Transcribing);
}

#[test]
fn mark_command_done_converts_only_the_matching_error_terminal() {
    let mut controller = SpeechController::default();
    let nonce = transcribing(&mut controller);
    // Not terminal yet.
    assert!(!controller.mark_command_done(nonce));
    controller
        .complete_error_code(nonce, Duration::from_secs(3), "state-race")
        .unwrap();
    assert!(
        !controller.mark_command_done(SpeechSessionNonce(nonce.0 + 1)),
        "another nonce"
    );
    assert_eq!(controller.status().status, SpeechStatusKind::Error);
    assert!(controller.mark_command_done(nonce));
    assert_eq!(controller.status().status, SpeechStatusKind::CommandDone);
    assert!(!controller.mark_command_done(nonce), "converted once");
    // The converted terminal still resets like any other.
    assert_eq!(
        controller.reset(nonce).unwrap().status,
        SpeechStatusKind::Idle
    );
}

#[test]
fn mark_command_done_never_rewrites_a_dictation_outcome() {
    let mut controller = SpeechController::default();
    let nonce = transcribing(&mut controller);
    controller
        .complete_copied(nonce, Duration::from_secs(3))
        .unwrap();
    assert!(!controller.mark_command_done(nonce));
    assert_eq!(controller.status().status, SpeechStatusKind::Copied);
}
