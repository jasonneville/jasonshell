//! Voice command mode: the fixed grammar, authorization of what was heard, the state machine and the privacy
//! boundary. Pure: no Tauri, no audio, no Win32.
//!
//! The speech runtime hands the finished transcript to `route_transcript`; for `SpeechIntent::Command` only the
//! command sink is called, so a command can never reach history, the clipboard, paste, logs or events. Only a
//! `VoiceFeedback` (a closed shape carrying at most a grammar label) leaves this module.
//!
//! Matching is whole-phrase equality after normalization: no prefix, no fuzzy matching, no filler words.

use crate::shell_action::{
    authorize, AutomationPolicy, Denial, Invoker, ShellAction, ShellActionKind,
};
use crate::window_snap::SnapAction;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

pub const MAX_GRAMMAR_ENTRIES: usize = 200;
pub const MAX_TRANSCRIPT_CHARS: usize = 400;
pub const VOICE_LISTEN_LIMIT: Duration = Duration::from_secs(10);
pub const VOICE_TRANSCRIBE_DEADLINE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------- speech intent and transcript

/// What a capture is for. The wire default is dictation so every existing caller is unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SpeechIntent {
    #[default]
    Dictation,
    Command,
}

/// A finished transcript. It has a redacted `Debug`, no `Display` and no `Serialize`.
pub struct Transcript(String);

impl Transcript {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Transcript(<redacted>)")
    }
}

/// The two places a finished transcript can go. `dictation` is history + clipboard + paste; `command` is the
/// matcher and nothing else.
pub trait TranscriptSinks {
    fn dictation(&mut self, transcript: Transcript);
    fn command(&mut self, transcript: Transcript);
}

pub fn route_transcript<S: TranscriptSinks + ?Sized>(
    intent: SpeechIntent,
    transcript: Transcript,
    sinks: &mut S,
) {
    match intent {
        SpeechIntent::Dictation => sinks.dictation(transcript),
        SpeechIntent::Command => sinks.command(transcript),
    }
}

// ---------------------------------------------------------------- feedback

/// `{"kind": listening|ran|denied|ambiguous|noMatch|busy|timeout|error, "label"?: string}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VoiceFeedback {
    Listening,
    Ran { label: String },
    Denied { label: String },
    Ambiguous,
    NoMatch,
    Busy,
    Timeout,
    Error,
}

// ---------------------------------------------------------------- grammar

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedEntry {
    pub id: String,
    pub label: String,
}

pub struct GrammarSource<'a> {
    pub quick_commands: &'a [NamedEntry],
    pub themes: &'a [NamedEntry],
}

#[derive(Clone)]
struct Candidate {
    action: ShellAction,
    display: String,
}

/// A matched phrase. `Debug` shows the kind and the display label, never transcript text.
#[derive(Clone)]
pub struct VoiceIntent {
    pub action: ShellAction,
    pub display: String,
}

impl fmt::Debug for VoiceIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceIntent")
            .field("kind", &self.action.kind)
            .field("display", &self.display)
            .finish()
    }
}

#[derive(Debug)]
pub enum VoiceMatch {
    Matched(VoiceIntent),
    Ambiguous { count: usize },
    NoMatch,
}

/// Built per request from the live Quick Command labels and the theme catalog.
pub struct Grammar {
    phrases: BTreeMap<String, Vec<Candidate>>,
}

/// Unicode lowercase; every non-alphanumeric character (including `-`) becomes a space; whitespace collapsed.
pub fn normalize_phrase(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(character.to_lowercase());
        } else {
            pending_space = true;
        }
    }
    out
}

fn is_minus_like(character: char) -> bool {
    matches!(
        character,
        '-' | '+' | '\u{2212}' | '\u{2013}' | '\u{2014}' | '\u{fe63}' | '\u{ff0d}'
    )
}

/// A digit directly preceded by a sign must never be dropped into a valid number.
fn has_signed_digit(text: &str) -> bool {
    let mut previous = None;
    for character in text.chars() {
        if character.is_ascii_digit() && previous.is_some_and(is_minus_like) {
            return true;
        }
        previous = Some(character);
    }
    false
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn word_value(word: &str) -> Option<u32> {
    ONES.iter().position(|w| *w == word).map(|v| v as u32)
}

fn tens_value(word: &str) -> Option<u32> {
    TENS.iter()
        .position(|w| *w == word)
        .map(|v| (v as u32 + 2) * 10)
}

/// `0..=100` from normalized words (`fifty five`, `one hundred`) or canonical digits.
fn parse_volume(phrase: &str) -> Option<u32> {
    let words: Vec<&str> = phrase.split(' ').collect();
    if words.iter().any(|word| word.is_empty()) {
        return None;
    }
    if words.len() == 1 {
        let word = words[0];
        if word.bytes().all(|b| b.is_ascii_digit()) {
            if word.len() > 3 || (word.len() > 1 && word.starts_with('0')) {
                return None;
            }
            return word.parse::<u32>().ok().filter(|v| *v <= 100);
        }
        return word_value(word).or_else(|| tens_value(word));
    }
    match words.as_slice() {
        ["one", "hundred"] => Some(100),
        [tens, ones] => {
            let tens = tens_value(tens)?;
            let ones = word_value(ones).filter(|v| (1..=9).contains(v))?;
            Some(tens + ones)
        }
        _ => None,
    }
}

const NAVIGATION: [(&str, ShellActionKind); 8] = [
    ("open search", ShellActionKind::ShowSearch),
    ("open terminal", ShellActionKind::ToggleTerminal),
    ("open stack", ShellActionKind::ToggleStackBrowser),
    ("open stack browser", ShellActionKind::ToggleStackBrowser),
    ("open quick commands", ShellActionKind::ToggleQuickCommands),
    ("open settings", ShellActionKind::ShowSettings),
    ("open process manager", ShellActionKind::ShowProcessManager),
    ("start snip", ShellActionKind::StartSnip),
];

fn navigation_label(kind: ShellActionKind) -> &'static str {
    match kind {
        ShellActionKind::ShowSearch => "Open Search",
        ShellActionKind::ToggleTerminal => "Open Terminal",
        ShellActionKind::ToggleStackBrowser => "Open Stack Browser",
        ShellActionKind::ToggleQuickCommands => "Open Quick Commands",
        ShellActionKind::ShowSettings => "Open Settings",
        ShellActionKind::ShowProcessManager => "Open Process Manager",
        _ => "Start screen snip",
    }
}

const MAX_DISPLAY_CHARS: usize = 80;

/// A label shown in feedback comes from user data (a Quick Command or theme name): control characters and
/// bidirectional formatting are dropped and the length is bounded, so it can neither garble nor spoof the line.
fn clean_display(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    cleaned.trim().chars().take(MAX_DISPLAY_CHARS).collect()
}

impl Grammar {
    pub fn build(source: &GrammarSource<'_>) -> Self {
        let mut grammar = Grammar {
            phrases: BTreeMap::new(),
        };
        for (phrase, kind) in NAVIGATION {
            grammar.add(
                phrase.to_string(),
                kind,
                None,
                navigation_label(kind).to_string(),
            );
        }
        for (phrase, target) in [("mute", "on"), ("unmute", "off"), ("toggle mute", "toggle")] {
            let display = match target {
                "on" => "Mute",
                "off" => "Unmute",
                _ => "Toggle mute",
            };
            grammar.add(
                phrase.to_string(),
                ShellActionKind::SetMute,
                Some(target),
                display.to_string(),
            );
        }
        for action in SnapAction::ALL {
            let name = action.kebab_name();
            let phrase = match action {
                SnapAction::Maximize => "maximize window".to_string(),
                SnapAction::Center => "center window".to_string(),
                SnapAction::Restore => "restore window".to_string(),
                _ => format!("snap {}", name.replace('-', " ")),
            };
            grammar.add(
                phrase,
                ShellActionKind::SnapWindow,
                Some(name),
                format!("Window: {}", action.label()),
            );
        }
        for entry in source.quick_commands.iter().take(MAX_GRAMMAR_ENTRIES) {
            let spoken = normalize_phrase(&entry.label);
            if spoken.is_empty() {
                continue;
            }
            grammar.add(
                format!("run {spoken}"),
                ShellActionKind::RunQuickCommand,
                Some(&entry.id),
                format!("Run {}", entry.label.trim()),
            );
            grammar.add(
                format!("stop {spoken}"),
                ShellActionKind::StopQuickCommand,
                Some(&entry.id),
                format!("Stop {}", entry.label.trim()),
            );
        }
        for entry in source.themes.iter().take(MAX_GRAMMAR_ENTRIES) {
            let spoken = normalize_phrase(&entry.label);
            if spoken.is_empty() {
                continue;
            }
            let display = format!("Theme {}", entry.label.trim());
            grammar.add(
                format!("switch theme to {spoken}"),
                ShellActionKind::SetTheme,
                Some(&entry.id),
                display.clone(),
            );
            grammar.add(
                format!("theme {spoken}"),
                ShellActionKind::SetTheme,
                Some(&entry.id),
                display,
            );
        }
        grammar
    }

    /// Entries whose action cannot be built (an id the registry would refuse) are left out.
    fn add(
        &mut self,
        phrase: String,
        kind: ShellActionKind,
        target: Option<&str>,
        display: String,
    ) {
        let display = clean_display(&display);
        if let Ok(action) = ShellAction::new(kind, target) {
            self.phrases
                .entry(phrase)
                .or_default()
                .push(Candidate { action, display });
        }
    }

    pub fn match_transcript(&self, text: &str) -> VoiceMatch {
        if text.chars().count() > MAX_TRANSCRIPT_CHARS || has_signed_digit(text) {
            return VoiceMatch::NoMatch;
        }
        let phrase = normalize_phrase(text);
        if phrase.is_empty() {
            return VoiceMatch::NoMatch;
        }
        if let Some(candidates) = self.phrases.get(&phrase) {
            return match candidates.as_slice() {
                [only] => VoiceMatch::Matched(VoiceIntent {
                    action: only.action.clone(),
                    display: only.display.clone(),
                }),
                many => VoiceMatch::Ambiguous { count: many.len() },
            };
        }
        if let Some(query) = phrase.strip_prefix("search for ") {
            return match ShellAction::new(ShellActionKind::SearchQuery, Some(query)) {
                Ok(action) => VoiceMatch::Matched(VoiceIntent {
                    action,
                    display: "Search".to_string(),
                }),
                Err(_) => VoiceMatch::NoMatch,
            };
        }
        if let Some(spoken) = phrase.strip_prefix("set volume to ") {
            return match parse_volume(spoken).and_then(|value| {
                ShellAction::new(ShellActionKind::SetVolume, Some(&value.to_string())).ok()
            }) {
                Some(action) => {
                    let display =
                        format!("Volume {}", action.target.as_deref().unwrap_or_default());
                    VoiceMatch::Matched(VoiceIntent { action, display })
                }
                None => VoiceMatch::NoMatch,
            };
        }
        VoiceMatch::NoMatch
    }
}

// ---------------------------------------------------------------- planning

pub enum VoicePlan {
    Execute {
        action: ShellAction,
        display: String,
    },
    Feedback(VoiceFeedback),
}

/// Redacted: an `Execute` plan can hold what was said (a search query), so only its kind and label are shown.
impl fmt::Debug for VoicePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Execute { action, display } => f
                .debug_struct("Execute")
                .field("kind", &action.kind)
                .field("display", display)
                .finish(),
            Self::Feedback(feedback) => f.debug_tuple("Feedback").field(feedback).finish(),
        }
    }
}

/// Matched + `authorize(Voice, ..)`. Ambiguity and no match execute nothing and say so; a mutation without
/// `allow_voice_mutations` is `Denied`. `display` comes from the grammar, never from the raw transcript.
pub fn plan_voice(grammar: &Grammar, policy: AutomationPolicy, transcript: &str) -> VoicePlan {
    match grammar.match_transcript(transcript) {
        VoiceMatch::NoMatch => VoicePlan::Feedback(VoiceFeedback::NoMatch),
        VoiceMatch::Ambiguous { count } => {
            tracing::debug!(count, "a voice phrase matched several entries");
            VoicePlan::Feedback(VoiceFeedback::Ambiguous)
        }
        VoiceMatch::Matched(intent) => {
            match authorize(Invoker::Voice, intent.action.kind, false, policy) {
                Ok(()) => VoicePlan::Execute {
                    action: intent.action,
                    display: intent.display,
                },
                Err(Denial::VoiceMutationsDisabled) => VoicePlan::Feedback(VoiceFeedback::Denied {
                    label: intent.display,
                }),
                Err(_) => VoicePlan::Feedback(VoiceFeedback::NoMatch),
            }
        }
    }
}

// ---------------------------------------------------------------- state machine

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceState {
    Idle,
    Listening { since: Instant },
    Transcribing { since: Instant },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleOutcome {
    StartCapture { session: u64 },
    StopCapture,
    RefusedBusy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timeout {
    ListenCap,
    TranscribeDeadline,
}

/// `Idle -> Listening -> Transcribing -> Idle`, time injected. One capture at a time, one `session` id per start.
#[derive(Debug)]
pub struct VoiceCommandMachine {
    state: VoiceState,
    session: u64,
}

impl Default for VoiceCommandMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceCommandMachine {
    pub fn new() -> Self {
        Self {
            state: VoiceState::Idle,
            session: 0,
        }
    }

    pub fn state(&self) -> VoiceState {
        self.state
    }

    /// The dictation hotkey is refused while command mode is active.
    pub fn dictation_allowed(&self) -> bool {
        self.state == VoiceState::Idle
    }

    pub fn toggle(&mut self, now: Instant, dictation_busy: bool) -> ToggleOutcome {
        match self.state {
            VoiceState::Idle => {
                if dictation_busy {
                    return ToggleOutcome::RefusedBusy;
                }
                self.session = self.session.wrapping_add(1);
                self.state = VoiceState::Listening { since: now };
                ToggleOutcome::StartCapture {
                    session: self.session,
                }
            }
            VoiceState::Listening { .. } => {
                self.state = VoiceState::Transcribing { since: now };
                ToggleOutcome::StopCapture
            }
            VoiceState::Transcribing { .. } => ToggleOutcome::RefusedBusy,
        }
    }

    /// True once, for the current session, while transcribing; the machine returns to idle.
    pub fn on_transcript(&mut self, session: u64) -> bool {
        if matches!(self.state, VoiceState::Transcribing { .. }) && session == self.session {
            self.state = VoiceState::Idle;
            true
        } else {
            false
        }
    }

    /// Escape on the indicator, graceful exit or lock: the session is discarded. True when there was one.
    pub fn cancel(&mut self) -> bool {
        let active = self.state != VoiceState::Idle;
        self.state = VoiceState::Idle;
        active
    }

    pub fn fail(&mut self) {
        self.state = VoiceState::Idle;
    }

    pub fn session(&self) -> u64 {
        self.session
    }

    pub fn poll(&mut self, now: Instant) -> Option<Timeout> {
        match self.state {
            VoiceState::Listening { since }
                if now.saturating_duration_since(since) >= VOICE_LISTEN_LIMIT =>
            {
                self.state = VoiceState::Transcribing { since: now };
                Some(Timeout::ListenCap)
            }
            VoiceState::Transcribing { since }
                if now.saturating_duration_since(since) >= VOICE_TRANSCRIBE_DEADLINE =>
            {
                self.state = VoiceState::Idle;
                Some(Timeout::TranscribeDeadline)
            }
            _ => None,
        }
    }
}
