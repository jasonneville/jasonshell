//! The one `ShellAction` registry shared by the CLI, user-set hotkeys and voice control.
//!
//! Everything here is pure: no Tauri, no Win32. A kind carries its level, its wire name and its target rule, and
//! `authorize` is the single table that decides who may run which level. The production executor lives in
//! `shell_executor.rs`; tests drive the same `Governor` with a fake executor.
//!
//! Security properties (contract A/B):
//! * there is no kind for workspaces, deletion, settings or the automation switches;
//! * targets are validated here, at the argv/settings/grammar edge, with exact rules and no OS access;
//! * mutations are serialised and rate limited by `MutationGate`;
//! * the audit line carries the verb and the outcome, never the target.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MUTATION_RATE_LIMIT: usize = 5;
pub const MUTATION_RATE_WINDOW: Duration = Duration::from_secs(10);
pub const MAX_QUICK_COMMAND_ID: usize = 64;
pub const MAX_SEARCH_QUERY_CHARS: usize = 200;
pub const MAX_THEME_ID: usize = 160;
const MAX_DIRECTORY_CHARS: usize = 260;
const MAX_FAILURE_MESSAGE_CHARS: usize = 300;

// ---------------------------------------------------------------- kinds

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub enum ShellActionKind {
    // Read-only.
    #[serde(rename = "status")]
    Status,
    #[serde(rename = "listQuickCommands")]
    ListQuickCommands,
    #[serde(rename = "listThemes")]
    ListThemes,
    #[serde(rename = "providers")]
    Providers,
    // UI: opens or toggles a first-party surface and changes nothing persistent.
    #[serde(rename = "showSearch")]
    ShowSearch,
    #[serde(rename = "toggleTerminal")]
    ToggleTerminal,
    #[serde(rename = "toggleStackBrowser")]
    ToggleStackBrowser,
    #[serde(rename = "toggleQuickCommands")]
    ToggleQuickCommands,
    /// Opens the Settings window. The wire name avoids the word "settings" on purpose: no registry
    /// name may suggest that an action can write settings.
    #[serde(rename = "showPreferences")]
    ShowSettings,
    #[serde(rename = "showProcessManager")]
    ShowProcessManager,
    #[serde(rename = "startSnip")]
    StartSnip,
    #[serde(rename = "searchQuery")]
    SearchQuery,
    // Mutating.
    #[serde(rename = "runQuickCommand")]
    RunQuickCommand,
    #[serde(rename = "stopQuickCommand")]
    StopQuickCommand,
    #[serde(rename = "setVolume")]
    SetVolume,
    #[serde(rename = "setMute")]
    SetMute,
    #[serde(rename = "setTheme")]
    SetTheme,
    #[serde(rename = "snapWindow")]
    SnapWindow,
    #[serde(rename = "toggleSpeech")]
    ToggleSpeech,
    #[serde(rename = "openStack")]
    OpenStack,
    #[serde(rename = "toggleVoiceCommand")]
    ToggleVoiceCommand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionLevel {
    ReadOnly,
    Ui,
    Mutating,
}

impl ShellActionKind {
    /// Every kind (the registry tests walk it: each needs a CLI verb, a level and a target rule).
    #[cfg(test)]
    pub const ALL: [ShellActionKind; 21] = [
        Self::Status,
        Self::ListQuickCommands,
        Self::ListThemes,
        Self::Providers,
        Self::ShowSearch,
        Self::ToggleTerminal,
        Self::ToggleStackBrowser,
        Self::ToggleQuickCommands,
        Self::ShowSettings,
        Self::ShowProcessManager,
        Self::StartSnip,
        Self::SearchQuery,
        Self::RunQuickCommand,
        Self::StopQuickCommand,
        Self::SetVolume,
        Self::SetMute,
        Self::SetTheme,
        Self::SnapWindow,
        Self::ToggleSpeech,
        Self::OpenStack,
        Self::ToggleVoiceCommand,
    ];

    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::ListQuickCommands => "listQuickCommands",
            Self::ListThemes => "listThemes",
            Self::Providers => "providers",
            Self::ShowSearch => "showSearch",
            Self::ToggleTerminal => "toggleTerminal",
            Self::ToggleStackBrowser => "toggleStackBrowser",
            Self::ToggleQuickCommands => "toggleQuickCommands",
            Self::ShowSettings => "showPreferences",
            Self::ShowProcessManager => "showProcessManager",
            Self::StartSnip => "startSnip",
            Self::SearchQuery => "searchQuery",
            Self::RunQuickCommand => "runQuickCommand",
            Self::StopQuickCommand => "stopQuickCommand",
            Self::SetVolume => "setVolume",
            Self::SetMute => "setMute",
            Self::SetTheme => "setTheme",
            Self::SnapWindow => "snapWindow",
            Self::ToggleSpeech => "toggleSpeech",
            Self::OpenStack => "openStack",
            Self::ToggleVoiceCommand => "toggleVoiceCommand",
        }
    }

    #[cfg(test)]
    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.wire_name() == name)
    }

    pub const fn level(self) -> ActionLevel {
        match self {
            Self::Status | Self::ListQuickCommands | Self::ListThemes | Self::Providers => {
                ActionLevel::ReadOnly
            }
            Self::ShowSearch
            | Self::ToggleTerminal
            | Self::ToggleStackBrowser
            | Self::ToggleQuickCommands
            | Self::ShowSettings
            | Self::ShowProcessManager
            | Self::StartSnip
            | Self::SearchQuery => ActionLevel::Ui,
            Self::RunQuickCommand
            | Self::StopQuickCommand
            | Self::SetVolume
            | Self::SetMute
            | Self::SetTheme
            | Self::SnapWindow
            | Self::ToggleSpeech
            | Self::OpenStack
            | Self::ToggleVoiceCommand => ActionLevel::Mutating,
        }
    }

    /// Only mutations are audited (verb and outcome, never arguments).
    pub const fn audited(self) -> bool {
        matches!(self.level(), ActionLevel::Mutating)
    }

    /// Whether the kind takes a target (and so requires one).
    pub const fn takes_target(self) -> bool {
        matches!(
            self,
            Self::SearchQuery
                | Self::RunQuickCommand
                | Self::StopQuickCommand
                | Self::SetVolume
                | Self::SetMute
                | Self::SetTheme
                | Self::SnapWindow
                | Self::OpenStack
        )
    }
}

/// The kinds a user-set hotkey may run: everything except the read-only kinds, the search text kind (it needs
/// text) and dictation (a standard slot owns it).
pub fn hotkey_bindable_kinds() -> &'static [ShellActionKind] {
    use ShellActionKind::*;
    const BINDABLE: [ShellActionKind; 15] = [
        ShowSearch,
        ToggleTerminal,
        ToggleStackBrowser,
        ToggleQuickCommands,
        ShowSettings,
        ShowProcessManager,
        StartSnip,
        RunQuickCommand,
        StopQuickCommand,
        SetVolume,
        SetMute,
        SetTheme,
        SnapWindow,
        OpenStack,
        ToggleVoiceCommand,
    ];
    &BINDABLE
}

// ---------------------------------------------------------------- actions and target validation

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellAction {
    pub kind: ShellActionKind,
    pub target: Option<String>,
}

impl ShellAction {
    /// Validates the target for `kind` without touching the OS. Ids, text and themes are trimmed; volume, mute,
    /// snap names and directories are exact.
    pub fn new(kind: ShellActionKind, target: Option<&str>) -> Result<Self, String> {
        use ShellActionKind::*;
        let name = kind.wire_name();
        if !kind.takes_target() {
            return match target {
                None => Ok(Self { kind, target: None }),
                Some(_) => Err(format!("{name} does not take an argument")),
            };
        }
        let Some(raw) = target else {
            return Err(format!("{name} requires an argument"));
        };
        let value = match kind {
            RunQuickCommand | StopQuickCommand => validate_quick_command_id(raw.trim())?,
            SetVolume => validate_volume(raw)?,
            SetMute => validate_mute(raw)?,
            SetTheme => validate_theme_id(raw.trim())?,
            SnapWindow => validate_snap_name(raw)?,
            SearchQuery => validate_search_query(raw.trim())?,
            OpenStack => {
                validate_directory_text(raw)?;
                raw
            }
            _ => unreachable!("takes_target covers exactly the kinds above"),
        };
        Ok(Self {
            kind,
            target: Some(value.to_string()),
        })
    }
}

fn validate_quick_command_id(value: &str) -> Result<&str, String> {
    if value.is_empty() {
        return Err("a quick command id is required".to_string());
    }
    if value.len() > MAX_QUICK_COMMAND_ID || !crate::settings::is_slug_safe_id(value) {
        return Err(
            "a quick command id uses lowercase letters, digits, '-' and '_' (at most 64)"
                .to_string(),
        );
    }
    Ok(value)
}

fn validate_volume(value: &str) -> Result<&str, String> {
    let canonical = !value.is_empty()
        && value.len() <= 3
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
        && value.parse::<u16>().is_ok_and(|volume| volume <= 100);
    if canonical {
        Ok(value)
    } else {
        Err("the volume is a whole number from 0 to 100".to_string())
    }
}

fn validate_mute(value: &str) -> Result<&str, String> {
    match value {
        "on" | "off" | "toggle" => Ok(value),
        _ => Err("mute takes on, off or toggle".to_string()),
    }
}

fn validate_theme_id(value: &str) -> Result<&str, String> {
    let mut chars = value.chars();
    let valid = value.len() <= MAX_THEME_ID
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if valid {
        Ok(value)
    } else {
        Err("a theme id uses letters, digits, '.', '_', ':' and '-' (at most 160)".to_string())
    }
}

fn validate_snap_name(value: &str) -> Result<&str, String> {
    if crate::window_snap::SnapAction::from_kebab(value).is_some() {
        Ok(value)
    } else {
        Err("unknown window layout; use left, right, top, bottom, top-left, maximize, center, restore, ...".to_string())
    }
}

fn validate_search_query(value: &str) -> Result<&str, String> {
    let count = value.chars().count();
    if count == 0 {
        return Err("the search text is empty".to_string());
    }
    if count > MAX_SEARCH_QUERY_CHARS {
        return Err("the search text is too long (at most 200 characters)".to_string());
    }
    if value.chars().any(char::is_control) {
        return Err("the search text must be a single line without control characters".to_string());
    }
    Ok(value)
}

const RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Textual gate for a directory argument: an absolute local `X:\...` path only. UNC, device and extended-length
/// forms, relative paths, `.`/`..` components, characters Windows forbids, reserved device names and trailing
/// dots or spaces are rejected before the file system is consulted.
pub fn validate_directory_text(text: &str) -> Result<(), String> {
    const BAD: &str = "the folder must be an absolute local path such as C:\\Users\\me\\Projects";
    if text.is_empty() || text.chars().count() > MAX_DIRECTORY_CHARS {
        return Err(BAD.to_string());
    }
    if text.chars().any(char::is_control) {
        return Err(BAD.to_string());
    }
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err(BAD.to_string());
    }
    let rest = &text[3..];
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    if rest.is_empty() {
        return Ok(());
    }
    for component in rest.split('\\') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(BAD.to_string());
        }
        if component
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/'))
        {
            return Err(BAD.to_string());
        }
        if component.ends_with('.') || component.ends_with(' ') {
            return Err(BAD.to_string());
        }
        let stem = component.split('.').next().unwrap_or(component);
        if RESERVED_DEVICE_NAMES
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(stem.trim_end()))
        {
            return Err(BAD.to_string());
        }
    }
    Ok(())
}

/// `validate_directory_text` plus a file-system check that the path is an existing directory (a junction or
/// symlink to one is allowed because `metadata` follows it).
pub fn resolve_existing_directory(text: &str) -> Result<std::path::PathBuf, String> {
    validate_directory_text(text)?;
    let path = std::path::PathBuf::from(text);
    match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_dir() => Ok(path),
        Ok(_) => Err("that path is not a directory".to_string()),
        Err(_) => Err("that folder does not exist or cannot be read".to_string()),
    }
}

// ---------------------------------------------------------------- authorization

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invoker {
    Cli,
    Hotkey,
    Voice,
}

impl Invoker {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Hotkey => "hotkey",
            Self::Voice => "voice",
        }
    }
}

/// The persisted switches, read for every request. `Default` is everything off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutomationPolicy {
    pub allow_mutations: bool,
    pub allow_voice_mutations: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denial {
    FlagMissing,
    MutationsDisabled,
    VoiceMutationsDisabled,
    NotAllowedForInvoker,
}

impl Denial {
    pub const fn code(self) -> &'static str {
        match self {
            Self::FlagMissing => "flagMissing",
            Self::MutationsDisabled => "mutationsDisabled",
            Self::VoiceMutationsDisabled => "voiceMutationsDisabled",
            Self::NotAllowedForInvoker => "notAllowedForInvoker",
        }
    }

    /// At most 300 characters and never an echo of the request.
    pub const fn message(self) -> &'static str {
        match self {
            Self::FlagMissing => {
                "local automation must be explicitly enabled for this request (--allow-local-automation)"
            }
            Self::MutationsDisabled => {
                "automation changes are off. Turn on 'Allow automation to make changes' in JasonShell Settings > Automation"
            }
            Self::VoiceMutationsDisabled => {
                "Voice changes are off. Turn them on in Settings > Automation."
            }
            Self::NotAllowedForInvoker => "that action cannot be run this way",
        }
    }
}

/// The one authorization table. The executor never decides a level.
pub fn authorize(
    invoker: Invoker,
    kind: ShellActionKind,
    cli_flag: bool,
    policy: AutomationPolicy,
) -> Result<(), Denial> {
    use ShellActionKind::*;
    match invoker {
        Invoker::Cli => {
            if !cli_flag {
                return Err(Denial::FlagMissing);
            }
            if kind.level() == ActionLevel::Mutating && !policy.allow_mutations {
                return Err(Denial::MutationsDisabled);
            }
            Ok(())
        }
        Invoker::Hotkey => {
            if hotkey_bindable_kinds().contains(&kind) {
                Ok(())
            } else {
                Err(Denial::NotAllowedForInvoker)
            }
        }
        Invoker::Voice => match kind.level() {
            ActionLevel::ReadOnly => Err(Denial::NotAllowedForInvoker),
            ActionLevel::Ui => Ok(()),
            ActionLevel::Mutating => match kind {
                RunQuickCommand | StopQuickCommand | SetVolume | SetMute | SetTheme
                | SnapWindow => {
                    if policy.allow_voice_mutations {
                        Ok(())
                    } else {
                        Err(Denial::VoiceMutationsDisabled)
                    }
                }
                _ => Err(Denial::NotAllowedForInvoker),
            },
        },
    }
}

// ---------------------------------------------------------------- serialisation gate and rate limit

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateDenial {
    Busy,
    RateLimited { retry_after: Duration },
}

impl GateDenial {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::RateLimited { .. } => "rateLimited",
        }
    }
}

#[derive(Debug)]
struct GateState {
    in_flight: bool,
    admitted: VecDeque<Instant>,
}

/// One mutation in flight (no queueing, so the 3 s exit admission is never starved) and at most `limit`
/// admitted CLI or voice mutations per sliding `window`. Hotkeys are serialised but never limited.
#[derive(Debug)]
pub struct MutationGate {
    limit: usize,
    window: Duration,
    state: Mutex<GateState>,
}

/// Releases the in-flight slot on drop, including after a failed or panicking execution.
#[derive(Debug)]
pub struct MutationPermit<'a> {
    gate: &'a MutationGate,
}

impl MutationGate {
    pub fn new(limit: usize, window: Duration) -> Self {
        Self {
            limit,
            window,
            state: Mutex::new(GateState {
                in_flight: false,
                admitted: VecDeque::new(),
            }),
        }
    }

    pub fn admit(&self, invoker: Invoker, now: Instant) -> Result<MutationPermit<'_>, GateDenial> {
        let mut state = self.lock();
        if state.in_flight {
            return Err(GateDenial::Busy);
        }
        if invoker != Invoker::Hotkey {
            while state
                .admitted
                .front()
                .is_some_and(|at| now.saturating_duration_since(*at) >= self.window)
            {
                state.admitted.pop_front();
            }
            if state.admitted.len() >= self.limit {
                let oldest = state.admitted.front().copied().unwrap_or(now);
                let elapsed = now.saturating_duration_since(oldest);
                let retry_after = self
                    .window
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(1));
                return Err(GateDenial::RateLimited { retry_after });
            }
            state.admitted.push_back(now);
        }
        state.in_flight = true;
        Ok(MutationPermit { gate: self })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for MutationPermit<'_> {
    fn drop(&mut self) {
        self.gate.lock().in_flight = false;
    }
}

// ---------------------------------------------------------------- audit

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditOutcome {
    Accepted,
    Rejected(&'static str),
    Failed(&'static str),
}

/// `automation invoker=<cli|hotkey|voice> verb=<wireName> outcome=<accepted|rejected:<code>|failed:<code>>`.
/// The action is only read for its kind: ids, paths and query text never reach the log.
pub fn audit_line(invoker: Invoker, action: &ShellAction, outcome: &AuditOutcome) -> String {
    let outcome = match outcome {
        AuditOutcome::Accepted => "accepted".to_string(),
        AuditOutcome::Rejected(code) => format!("rejected:{code}"),
        AuditOutcome::Failed(code) => format!("failed:{code}"),
    };
    format!(
        "automation invoker={} verb={} outcome={outcome}",
        invoker.name(),
        action.kind.wire_name()
    )
}

// ---------------------------------------------------------------- executor seam

#[derive(Clone, Debug, PartialEq)]
pub struct ActionOutput {
    pub message: String,
    pub data: Option<Value>,
}

impl ActionOutput {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(message: impl Into<String>, data: Value) -> Self {
        Self {
            message: message.into(),
            data: Some(data),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCode {
    Exiting,
    NotFound,
    InvalidTarget,
    Unavailable,
    Busy,
    Failed,
}

impl FailureCode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Exiting => "exiting",
            Self::NotFound => "notFound",
            Self::InvalidTarget => "invalidTarget",
            Self::Unavailable => "unavailable",
            Self::Busy => "busy",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionFailure {
    pub code: FailureCode,
    pub message: String,
}

impl ActionFailure {
    /// The message is capped at 300 characters (it travels in a reply): keep it free of paths and arguments.
    pub fn new(code: FailureCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message
                .into()
                .chars()
                .take(MAX_FAILURE_MESSAGE_CHARS)
                .collect(),
        }
    }
}

pub trait ShellExecutor: Send + Sync {
    fn execute(&self, action: &ShellAction) -> Result<ActionOutput, ActionFailure>;
}

/// Everything one governed run needs: policy read per request, the process-wide gate, an injected clock and the
/// audit sink. The CLI handler, the hotkey thread and the voice router all run actions through it.
pub struct Governor<'a> {
    pub executor: &'a dyn ShellExecutor,
    pub policy: &'a dyn Fn() -> AutomationPolicy,
    pub gate: &'a MutationGate,
    pub now: &'a dyn Fn() -> Instant,
    pub audit: &'a dyn Fn(&str),
}

pub enum Governed {
    Denied(Denial),
    Gated(GateDenial),
    Executed(Result<ActionOutput, ActionFailure>),
}

impl Governor<'_> {
    /// authorize -> (mutations only) gate -> execute -> audit. Denials happen before the gate, so a rejected
    /// request never spends the rate limit.
    pub fn run(&self, invoker: Invoker, action: &ShellAction, cli_flag: bool) -> Governed {
        let audited = action.kind.audited();
        let policy = (self.policy)();
        if let Err(denial) = authorize(invoker, action.kind, cli_flag, policy) {
            if audited {
                (self.audit)(&audit_line(
                    invoker,
                    action,
                    &AuditOutcome::Rejected(denial.code()),
                ));
            }
            return Governed::Denied(denial);
        }
        let _permit = if audited {
            match self.gate.admit(invoker, (self.now)()) {
                Ok(permit) => Some(permit),
                Err(denial) => {
                    (self.audit)(&audit_line(
                        invoker,
                        action,
                        &AuditOutcome::Rejected(denial.code()),
                    ));
                    return Governed::Gated(denial);
                }
            }
        } else {
            None
        };
        let result = self.executor.execute(action);
        if audited {
            let outcome = match &result {
                Ok(_) => AuditOutcome::Accepted,
                Err(failure) => AuditOutcome::Failed(failure.code.code()),
            };
            (self.audit)(&audit_line(invoker, action, &outcome));
        }
        Governed::Executed(result)
    }
}

// ---------------------------------------------------------------- read-only output shapes

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatusData {
    pub version: String,
    pub forwarding: String,
    pub mutations_enabled: bool,
    pub voice_mutations_enabled: bool,
    pub speech: String,
    pub voice_command: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListEntry {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThemeEntry {
    pub id: String,
    pub label: String,
    pub custom: bool,
}
