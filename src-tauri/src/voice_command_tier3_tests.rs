//! Tier 3 item 4 (D) RED tests: voice command mode (pure grammar matcher, authorization, state machine, privacy).
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod voice_command;`
//!   `#[cfg(test)] #[path = "voice_command_tier3_tests.rs"] mod voice_command_tier3_tests;`
//! `voice_command.rs` is pure: no Tauri, no audio, no Win32. The speech runtime calls `plan_voice` with the finished
//! transcript and routes the result; it never stores the transcript (contract D). Contract: item4-contract.md section D.

use crate::shell_action::{AutomationPolicy, ShellAction, ShellActionKind};
use crate::voice_command::{
    normalize_phrase, plan_voice, route_transcript, Grammar, GrammarSource, NamedEntry,
    SpeechIntent, Timeout, ToggleOutcome, Transcript, TranscriptSinks, VoiceCommandMachine,
    VoiceFeedback, VoiceMatch, VoicePlan, VoiceState, MAX_GRAMMAR_ENTRIES, MAX_TRANSCRIPT_CHARS,
    VOICE_LISTEN_LIMIT, VOICE_TRANSCRIBE_DEADLINE,
};
use std::time::{Duration, Instant};

const OFF: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: false,
};
const VOICE_ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: true,
};
const CLI_ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: true,
    allow_voice_mutations: false,
};

fn entry(id: &str, label: &str) -> NamedEntry {
    NamedEntry {
        id: id.to_string(),
        label: label.to_string(),
    }
}

fn grammar() -> Grammar {
    Grammar::build(&GrammarSource {
        quick_commands: &[
            entry("build", "Build"),
            entry("deploy-prod", "Deploy to Prod"),
            entry("lint", "Lint!"),
        ],
        themes: &[
            entry("tokyo-night", "Tokyo Night"),
            entry("base-dark", "Base Dark"),
        ],
    })
}

fn matched(grammar: &Grammar, text: &str) -> ShellAction {
    match grammar.match_transcript(text) {
        VoiceMatch::Matched(intent) => intent.action,
        other => panic!("{text:?} should match, got {other:?}"),
    }
}

fn is_no_match(grammar: &Grammar, text: &str) -> bool {
    matches!(grammar.match_transcript(text), VoiceMatch::NoMatch)
}

// ---------------------------------------------------------------- normalization

#[test]
fn normalization_lowercases_strips_punctuation_and_collapses_whitespace() {
    assert_eq!(normalize_phrase("  Open   Search. "), "open search");
    assert_eq!(normalize_phrase("RUN, BUILD!"), "run build");
    assert_eq!(normalize_phrase("run\tbuild\n"), "run build");
    assert_eq!(normalize_phrase("Build-All"), "build all");
    assert_eq!(normalize_phrase("..."), "");
    assert_eq!(normalize_phrase(""), "");
}

#[test]
fn normalization_never_panics_on_odd_unicode() {
    for text in [
        "RUN B\u{130}LD",
        "\u{202e}run build",
        "run\u{0}build",
        "\u{1f600}",
        "ﬁ",
        "run b\u{301}uild",
    ] {
        let _ = normalize_phrase(text);
        let _ = grammar().match_transcript(text);
    }
}

// ---------------------------------------------------------------- fixed grammar

#[test]
fn navigation_phrases_match_exactly_after_normalization() {
    let g = grammar();
    for (phrase, kind) in [
        ("open search", ShellActionKind::ShowSearch),
        ("Open Search.", ShellActionKind::ShowSearch),
        ("OPEN   SEARCH", ShellActionKind::ShowSearch),
        ("open terminal", ShellActionKind::ToggleTerminal),
        ("open stack", ShellActionKind::ToggleStackBrowser),
        ("open stack browser", ShellActionKind::ToggleStackBrowser),
        ("open quick commands", ShellActionKind::ToggleQuickCommands),
        ("open settings", ShellActionKind::ShowSettings),
        ("open process manager", ShellActionKind::ShowProcessManager),
        ("start snip", ShellActionKind::StartSnip),
    ] {
        let action = matched(&g, phrase);
        assert_eq!(action.kind, kind, "{phrase}");
        assert_eq!(action.target, None, "{phrase}");
    }
}

#[test]
fn search_for_prefills_the_query_and_needs_a_bounded_non_empty_one() {
    let g = grammar();
    let action = matched(&g, "search for annual report");
    assert_eq!(action.kind, ShellActionKind::SearchQuery);
    assert_eq!(action.target.as_deref(), Some("annual report"));
    assert!(is_no_match(&g, "search for"));
    assert!(is_no_match(&g, "search for ..."));
    let long = format!("search for {}", "q ".repeat(150));
    assert!(is_no_match(&g, &long));
}

#[test]
fn quick_command_labels_resolve_to_ids_with_run_and_stop() {
    let g = grammar();
    let run = matched(&g, "run build");
    assert_eq!(
        (run.kind, run.target.as_deref()),
        (ShellActionKind::RunQuickCommand, Some("build"))
    );
    let stop = matched(&g, "Stop Build.");
    assert_eq!(
        (stop.kind, stop.target.as_deref()),
        (ShellActionKind::StopQuickCommand, Some("build"))
    );
    let deploy = matched(&g, "run deploy to prod");
    assert_eq!(deploy.target.as_deref(), Some("deploy-prod"));
    // Punctuation in a label is ignored on both sides.
    assert_eq!(matched(&g, "run lint").target.as_deref(), Some("lint"));
}

#[test]
fn theme_labels_resolve_with_switch_theme_to_or_theme() {
    let g = grammar();
    for phrase in ["switch theme to tokyo night", "theme tokyo night"] {
        let action = matched(&g, phrase);
        assert_eq!(action.kind, ShellActionKind::SetTheme, "{phrase}");
        assert_eq!(action.target.as_deref(), Some("tokyo-night"), "{phrase}");
    }
}

#[test]
fn volume_accepts_digits_and_number_words_from_zero_to_one_hundred() {
    let g = grammar();
    for (phrase, value) in [
        ("set volume to 50", "50"),
        ("set volume to 0", "0"),
        ("set volume to 100", "100"),
        ("set volume to 50%", "50"),
        ("set volume to zero", "0"),
        ("set volume to fifty", "50"),
        ("set volume to fifty five", "55"),
        ("set volume to fifty-five", "55"),
        ("set volume to twenty one", "21"),
        ("set volume to ninety nine", "99"),
        ("set volume to one hundred", "100"),
        ("set volume to seven", "7"),
        ("set volume to thirteen", "13"),
    ] {
        let action = matched(&g, phrase);
        assert_eq!(action.kind, ShellActionKind::SetVolume, "{phrase}");
        assert_eq!(action.target.as_deref(), Some(value), "{phrase}");
    }
    for phrase in [
        "set volume to 101",
        "set volume to -5",
        "set volume to +5",
        "set volume to minus five",
        "set volume to 050",
        "set volume to 5 0",
        "set volume to one hundred one",
        "set volume to fifty five five",
        "set volume to five hundred",
        "set volume to",
        "set volume",
        "set volume to loud",
        "set volume to 1e2",
    ] {
        assert!(is_no_match(&g, phrase), "{phrase:?}");
    }
}

#[test]
fn mute_phrases() {
    let g = grammar();
    assert_eq!(matched(&g, "mute").target.as_deref(), Some("on"));
    assert_eq!(matched(&g, "unmute").target.as_deref(), Some("off"));
    assert_eq!(matched(&g, "toggle mute").target.as_deref(), Some("toggle"));
    assert_eq!(matched(&g, "mute").kind, ShellActionKind::SetMute);
}

#[test]
fn snap_phrases_use_the_same_sixteen_actions() {
    let g = grammar();
    for (phrase, target) in [
        ("snap left", "left"),
        ("snap right", "right"),
        ("snap top", "top"),
        ("snap bottom", "bottom"),
        ("snap top left", "top-left"),
        ("snap bottom right", "bottom-right"),
        ("snap left third", "left-third"),
        ("snap center third", "center-third"),
        ("snap right two thirds", "right-two-thirds"),
        ("maximize window", "maximize"),
        ("center window", "center"),
        ("restore window", "restore"),
    ] {
        let action = matched(&g, phrase);
        assert_eq!(action.kind, ShellActionKind::SnapWindow, "{phrase}");
        assert_eq!(action.target.as_deref(), Some(target), "{phrase}");
    }
    assert!(is_no_match(&g, "snap middle"));
    assert!(is_no_match(&g, "close window"));
    assert!(is_no_match(&g, "minimize window"));
}

#[test]
fn the_grammar_cannot_reach_dictation_recursion_paths_workspaces_or_settings() {
    let g = grammar();
    for phrase in [
        "toggle speech",
        "start dictation",
        "voice command",
        "start voice command",
        "open folder c users",
        "open stack at c users",
        "delete workspace main",
        "activate workspace main",
        "allow automation",
        "turn on voice mutations",
        "enable mutations",
        "set automation on",
        "exit",
        "quit jasonshell",
        "shut down",
        "run cmd",
        "execute calc",
        "open calc",
    ] {
        assert!(is_no_match(&g, phrase), "{phrase:?}");
    }
}

// ---------------------------------------------------------------- near matches and ambiguity do nothing

#[test]
fn near_matches_and_extra_words_never_match() {
    let g = grammar();
    for phrase in [
        "run buid",
        "run builds",
        "run build please",
        "please run build",
        "run the build",
        "run build and deploy to prod",
        "runbuild",
        "run",
        "stop",
        "run  ",
        "open",
        "open searches",
        "open the search",
        "search",
        "theme",
        "theme tokyo",
        "switch theme to tokyo",
        "tokyo night",
        "build",
        "set volume to fifty please",
        "",
        "   ",
        "...",
    ] {
        assert!(is_no_match(&g, phrase), "{phrase:?}");
    }
}

#[test]
fn a_label_that_is_a_prefix_of_another_matches_only_exactly() {
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[entry("build", "Build"), entry("build-all", "Build all")],
        themes: &[],
    });
    assert_eq!(matched(&g, "run build").target.as_deref(), Some("build"));
    assert_eq!(
        matched(&g, "run build all").target.as_deref(),
        Some("build-all")
    );
}

#[test]
fn two_entries_with_the_same_spoken_form_are_ambiguous_and_nothing_matches() {
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[
            entry("build-a", "Build"),
            entry("build-b", "build!"),
            entry("lint", "Lint"),
        ],
        themes: &[entry("one", "Calm"), entry("two", "calm")],
    });
    assert!(matches!(
        g.match_transcript("run build"),
        VoiceMatch::Ambiguous { .. }
    ));
    assert!(matches!(
        g.match_transcript("stop build"),
        VoiceMatch::Ambiguous { .. }
    ));
    assert!(matches!(
        g.match_transcript("theme calm"),
        VoiceMatch::Ambiguous { .. }
    ));
    assert_eq!(matched(&g, "run lint").target.as_deref(), Some("lint"));
    match g.match_transcript("run build") {
        VoiceMatch::Ambiguous { count } => assert_eq!(count, 2),
        other => panic!("{other:?}"),
    }
}

#[test]
fn labels_that_normalize_to_nothing_are_not_in_the_grammar() {
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[
            entry("blank", "  "),
            entry("symbols", "!!!"),
            entry("real", "Real"),
        ],
        themes: &[],
    });
    assert!(is_no_match(&g, "run"));
    assert!(is_no_match(&g, "run "));
    assert_eq!(matched(&g, "run real").target.as_deref(), Some("real"));
}

#[test]
fn grammar_size_and_transcript_length_are_bounded() {
    assert_eq!(MAX_GRAMMAR_ENTRIES, 200);
    let many: Vec<NamedEntry> = (0..250)
        .map(|i| entry(&format!("cmd-{i}"), &format!("Command {i}")))
        .collect();
    let g = Grammar::build(&GrammarSource {
        quick_commands: &many,
        themes: &[],
    });
    assert_eq!(
        matched(&g, "run command 5").target.as_deref(),
        Some("cmd-5")
    );
    assert!(is_no_match(&g, "run command 249"));
    assert_eq!(MAX_TRANSCRIPT_CHARS, 400);
    let long = format!("open search {}", "x".repeat(MAX_TRANSCRIPT_CHARS));
    assert!(is_no_match(&g, &long));
}

// ---------------------------------------------------------------- authorization and feedback

#[test]
fn navigation_always_executes_and_mutations_need_the_voice_setting() {
    let g = grammar();
    for policy in [OFF, CLI_ON, VOICE_ON] {
        assert!(matches!(
            plan_voice(&g, policy, "open settings"),
            VoicePlan::Execute { .. }
        ));
        assert!(matches!(
            plan_voice(&g, policy, "search for reports"),
            VoicePlan::Execute { .. }
        ));
    }
    for phrase in [
        "run build",
        "stop build",
        "mute",
        "set volume to 10",
        "theme tokyo night",
        "snap left",
    ] {
        for policy in [OFF, CLI_ON] {
            match plan_voice(&g, policy, phrase) {
                VoicePlan::Feedback(VoiceFeedback::Denied { .. }) => {}
                other => panic!("{phrase} with {policy:?} should be denied, got {other:?}"),
            }
        }
        match plan_voice(&g, VOICE_ON, phrase) {
            VoicePlan::Execute { action, .. } => assert!(
                matches!(
                    action.kind.level(),
                    crate::shell_action::ActionLevel::Mutating
                ),
                "{phrase}"
            ),
            other => panic!("{phrase} with the voice setting should execute, got {other:?}"),
        }
    }
}

#[test]
fn ambiguity_and_no_match_execute_nothing_and_say_so() {
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[entry("a", "Same"), entry("b", "same")],
        themes: &[],
    });
    assert!(matches!(
        plan_voice(&g, VOICE_ON, "run same"),
        VoicePlan::Feedback(VoiceFeedback::Ambiguous)
    ));
    assert!(matches!(
        plan_voice(&g, VOICE_ON, "run something else"),
        VoicePlan::Feedback(VoiceFeedback::NoMatch)
    ));
    assert!(matches!(
        plan_voice(&g, VOICE_ON, ""),
        VoicePlan::Feedback(VoiceFeedback::NoMatch)
    ));
}

#[test]
fn feedback_never_contains_what_was_heard() {
    let g = grammar();
    let secret = "hunter2 my bank password";
    for (policy, text) in [
        (VOICE_ON, secret.to_string()),
        (VOICE_ON, format!("run {secret}")),
        (OFF, "run build".to_string()),
        (OFF, format!("search for {secret}")),
    ] {
        let plan = plan_voice(&g, policy, &text);
        let json = match &plan {
            VoicePlan::Feedback(feedback) => serde_json::to_string(feedback).unwrap(),
            VoicePlan::Execute { display, .. } => display.clone(),
        };
        assert!(!json.contains("hunter2"), "{json}");
        assert!(!json.contains("bank"), "{json}");
    }
    // The match result and the plan debug output carry no raw transcript either.
    let debug = format!("{:?}", g.match_transcript(secret));
    assert!(!debug.contains("hunter2"), "{debug}");
}

#[test]
fn the_display_text_for_a_query_is_generic_and_for_a_command_is_its_label() {
    let g = grammar();
    match plan_voice(&g, VOICE_ON, "search for private thing") {
        VoicePlan::Execute { display, .. } => assert!(!display.contains("private"), "{display}"),
        other => panic!("{other:?}"),
    }
    match plan_voice(&g, VOICE_ON, "run build") {
        VoicePlan::Execute { display, .. } => assert!(display.contains("Build"), "{display}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn feedback_json_has_a_closed_shape() {
    for (feedback, kind, label) in [
        (VoiceFeedback::Listening, "listening", None),
        (
            VoiceFeedback::Ran {
                label: "Run Build".into(),
            },
            "ran",
            Some("Run Build"),
        ),
        (
            VoiceFeedback::Denied {
                label: "Run Build".into(),
            },
            "denied",
            Some("Run Build"),
        ),
        (VoiceFeedback::Ambiguous, "ambiguous", None),
        (VoiceFeedback::NoMatch, "noMatch", None),
        (VoiceFeedback::Busy, "busy", None),
        (VoiceFeedback::Timeout, "timeout", None),
        (VoiceFeedback::Error, "error", None),
    ] {
        let json = serde_json::to_value(&feedback).unwrap();
        assert_eq!(json["kind"], kind);
        match label {
            Some(label) => assert_eq!(json["label"], label),
            None => assert!(json.get("label").is_none(), "{json}"),
        }
        assert!(json.as_object().unwrap().len() <= 2, "{json}");
    }
}

// ---------------------------------------------------------------- state machine

fn t0() -> Instant {
    Instant::now()
}

#[test]
fn a_toggle_starts_listening_and_a_second_toggle_stops_into_transcribing() {
    let mut machine = VoiceCommandMachine::new();
    assert_eq!(machine.state(), VoiceState::Idle);
    assert!(machine.dictation_allowed());
    let now = t0();
    assert!(matches!(
        machine.toggle(now, false),
        ToggleOutcome::StartCapture { .. }
    ));
    assert!(matches!(machine.state(), VoiceState::Listening { .. }));
    assert!(!machine.dictation_allowed());
    assert_eq!(machine.toggle(now, false), ToggleOutcome::StopCapture);
    assert!(matches!(machine.state(), VoiceState::Transcribing { .. }));
    assert!(!machine.dictation_allowed());
    // Pressing again while the transcript is pending is ignored, not queued.
    assert_eq!(machine.toggle(now, false), ToggleOutcome::RefusedBusy);
    assert!(matches!(machine.state(), VoiceState::Transcribing { .. }));
}

#[test]
fn command_mode_refuses_to_start_while_dictation_is_recording_or_transcribing() {
    let mut machine = VoiceCommandMachine::new();
    assert_eq!(machine.toggle(t0(), true), ToggleOutcome::RefusedBusy);
    assert_eq!(machine.state(), VoiceState::Idle);
    // After dictation ends the same press works.
    assert!(matches!(
        machine.toggle(t0(), false),
        ToggleOutcome::StartCapture { .. }
    ));
}

#[test]
fn a_transcript_is_accepted_once_for_the_current_session_only() {
    let mut machine = VoiceCommandMachine::new();
    let now = t0();
    let ToggleOutcome::StartCapture { session } = machine.toggle(now, false) else {
        panic!("start expected");
    };
    assert!(
        !machine.on_transcript(session),
        "no transcript while still listening"
    );
    machine.toggle(now, false);
    assert!(
        !machine.on_transcript(session + 1),
        "a different session is stale"
    );
    assert!(machine.on_transcript(session));
    assert_eq!(machine.state(), VoiceState::Idle);
    assert!(
        !machine.on_transcript(session),
        "a transcript is consumed once"
    );
}

#[test]
fn cancel_discards_the_session_and_a_late_transcript_from_it_is_dropped() {
    let mut machine = VoiceCommandMachine::new();
    let now = t0();
    assert!(!machine.cancel(), "nothing to cancel while idle");
    let ToggleOutcome::StartCapture { session: first } = machine.toggle(now, false) else {
        panic!()
    };
    machine.toggle(now, false);
    assert!(machine.cancel());
    assert_eq!(machine.state(), VoiceState::Idle);
    let ToggleOutcome::StartCapture { session: second } = machine.toggle(now, false) else {
        panic!()
    };
    assert_ne!(first, second);
    machine.toggle(now, false);
    assert!(
        !machine.on_transcript(first),
        "the cancelled session's transcript must not run"
    );
    assert!(machine.on_transcript(second));
}

#[test]
fn listening_is_capped_at_ten_seconds_and_still_processes_what_was_said() {
    assert_eq!(VOICE_LISTEN_LIMIT, Duration::from_secs(10));
    let mut machine = VoiceCommandMachine::new();
    let start = t0();
    machine.toggle(start, false);
    assert_eq!(machine.poll(start + Duration::from_secs(9)), None);
    assert!(matches!(machine.state(), VoiceState::Listening { .. }));
    assert_eq!(
        machine.poll(start + VOICE_LISTEN_LIMIT),
        Some(Timeout::ListenCap)
    );
    assert!(matches!(machine.state(), VoiceState::Transcribing { .. }));
}

#[test]
fn a_missing_transcript_times_out_to_idle_with_feedback() {
    assert_eq!(VOICE_TRANSCRIBE_DEADLINE, Duration::from_secs(20));
    let mut machine = VoiceCommandMachine::new();
    let start = t0();
    machine.toggle(start, false);
    machine.toggle(start, false);
    assert_eq!(machine.poll(start + Duration::from_secs(19)), None);
    assert_eq!(
        machine.poll(start + VOICE_TRANSCRIBE_DEADLINE),
        Some(Timeout::TranscribeDeadline)
    );
    assert_eq!(machine.state(), VoiceState::Idle);
    assert_eq!(machine.poll(start + Duration::from_secs(60)), None);
}

#[test]
fn a_failed_capture_or_transcription_returns_to_idle() {
    let mut machine = VoiceCommandMachine::new();
    machine.toggle(t0(), false);
    machine.fail();
    assert_eq!(machine.state(), VoiceState::Idle);
    assert!(machine.dictation_allowed());
    machine.fail();
    assert_eq!(machine.state(), VoiceState::Idle);
}

// ---------------------------------------------------------------- privacy: no history, clipboard, paste or logs

#[derive(Default)]
struct Sinks {
    dictation: Vec<String>,
    command: Vec<String>,
}

impl TranscriptSinks for Sinks {
    fn dictation(&mut self, transcript: Transcript) {
        self.dictation.push(transcript.as_str().to_string());
    }
    fn command(&mut self, transcript: Transcript) {
        self.command.push(transcript.as_str().to_string());
    }
}

#[test]
fn a_command_session_transcript_reaches_only_the_command_sink() {
    let mut sinks = Sinks::default();
    route_transcript(
        SpeechIntent::Command,
        Transcript::new("run build".into()),
        &mut sinks,
    );
    assert_eq!(sinks.command, ["run build"]);
    assert!(
        sinks.dictation.is_empty(),
        "the dictation sink is the history + clipboard + paste path; a command must never reach it"
    );
}

#[test]
fn a_dictation_session_is_unchanged() {
    let mut sinks = Sinks::default();
    route_transcript(
        SpeechIntent::Dictation,
        Transcript::new("hello".into()),
        &mut sinks,
    );
    assert_eq!(sinks.dictation, ["hello"]);
    assert!(sinks.command.is_empty());
}

#[test]
fn the_transcript_type_is_redacted_in_debug_output() {
    let transcript = Transcript::new("hunter2".into());
    let debug = format!("{transcript:?}");
    assert!(!debug.contains("hunter2"), "{debug}");
    let wrapped = format!("{:?}", Some(&transcript));
    assert!(!wrapped.contains("hunter2"), "{wrapped}");
}

#[test]
fn the_speech_intent_defaults_to_dictation_on_the_wire() {
    assert_eq!(SpeechIntent::default(), SpeechIntent::Dictation);
    let old: crate::speech::StartSpeechCaptureRequest =
        serde_json::from_str(r#"{"reservationId":7}"#).unwrap();
    assert_eq!(old.intent, SpeechIntent::Dictation);
    let command: crate::speech::StartSpeechCaptureRequest =
        serde_json::from_str(r#"{"reservationId":7,"intent":"command"}"#).unwrap();
    assert_eq!(command.intent, SpeechIntent::Command);
    assert!(
        serde_json::from_str::<crate::speech::StartSpeechCaptureRequest>(
            r#"{"reservationId":7,"intent":"bogus"}"#
        )
        .is_err()
    );
}

// ---------------------------------------------------------------- labels shown to the user come from the grammar, bounded and clean

#[test]
fn display_labels_drop_control_characters_and_are_bounded() {
    let hostile = format!("Build\u{202e}\u{7}\n\t{}", "x".repeat(200));
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[entry("hostile", &hostile)],
        themes: &[entry("t", &format!("Theme\u{1b}[31m{}", "y".repeat(200)))],
    });
    let spoken = normalize_phrase(&hostile);
    for phrase in [format!("run {spoken}"), format!("stop {spoken}")] {
        match plan_voice(&g, VOICE_ON, &phrase) {
            VoicePlan::Execute { display, .. } => {
                assert!(
                    !display.chars().any(|c| c.is_control() || c == '\u{202e}'),
                    "{display:?}"
                );
                assert!(
                    display.chars().count() <= 80,
                    "{} chars",
                    display.chars().count()
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_denied_feedback_carries_the_same_clean_label() {
    let g = Grammar::build(&GrammarSource {
        quick_commands: &[entry("b", "Build\u{202e}\u{7}")],
        themes: &[],
    });
    match plan_voice(&g, OFF, "run build") {
        VoicePlan::Feedback(VoiceFeedback::Denied { label }) => {
            assert!(
                !label.chars().any(|c| c.is_control() || c == '\u{202e}'),
                "{label:?}"
            );
            assert!(label.contains("Build"));
        }
        other => panic!("{other:?}"),
    }
}
