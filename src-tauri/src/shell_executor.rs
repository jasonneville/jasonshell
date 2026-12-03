//! `AppExecutor`: the one production `ShellExecutor`, shared by the CLI pipe handler, user-set hotkeys and voice
//! commands. It replaces the old `AppSink` and the hotkey thread's `match`.
//!
//! Every arm first takes `graceful_exit::admit_mutation` (an exiting instance answers `Exiting`) and goes through
//! an existing, revalidated entry point: the same targeted events the hotkeys use, the Search quick command
//! launch, the audio MTA worker, `window_snap`, the speech runtime. The level of a verb is decided by
//! `shell_action::authorize` before an executor is reached, never here.

use crate::contracts::events;
use crate::settings::HotkeyActionTargets;
use crate::shell_action::{
    resolve_existing_directory, ActionFailure, ActionOutput, AutomationPolicy, FailureCode,
    Governed, Governor, Invoker, ListEntry, MutationGate, ShellAction, ShellActionKind,
    ShellExecutor, StatusData, ThemeEntry, MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW,
};
use crate::shell_windows::TOP_BAR_LABEL;
use crate::voice_command::{
    plan_voice, Grammar, GrammarSource, NamedEntry, VoiceFeedback, VoiceMatch, VoicePlan,
};
use serde::Serialize;
use serde_json::json;
use std::sync::LazyLock;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};

const BUILTIN_PROVIDERS: &str =
    "apps, bookmarks, calculator, everything, files, open-windows, quick-commands, settings, web";
/// Listings must fit one pipe reply frame (16 KiB) with room for the envelope.
const MAX_LIST_JSON_BYTES: usize = 10_000;
const MAX_LIST_ENTRIES: usize = 200;
/// How long the folder existence check of `stack open` may take before the request is refused.
const FOLDER_CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// Probe threads that have not finished yet (a disconnected drive can block one for a long time). At the cap a new
/// `stack open` is refused without spawning, so a stuck drive cannot pile up threads.
const MAX_LIVE_FOLDER_PROBES: usize = 2;
static LIVE_FOLDER_PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts one live probe thread; released when the thread really ends, not when the caller stops waiting.
struct ProbeSlot(&'static std::sync::atomic::AtomicUsize);

impl ProbeSlot {
    fn take(live: &'static std::sync::atomic::AtomicUsize, max: usize) -> Option<Self> {
        use std::sync::atomic::Ordering;
        live.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < max).then_some(count + 1)
        })
        .ok()
        .map(|_| Self(live))
    }
}

impl Drop for ProbeSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Runs `check` on its own thread and waits at most `wait`; the mutation gate is held by the caller, so this must
/// stay bounded. At `max` live probes it answers `unavailable` without spawning. A late answer is dropped.
fn probe_folder(
    text: &str,
    wait: std::time::Duration,
    check: impl FnOnce(&str) -> Result<std::path::PathBuf, String> + Send + 'static,
    live: &'static std::sync::atomic::AtomicUsize,
    max: usize,
) -> Result<std::path::PathBuf, ActionFailure> {
    let Some(slot) = ProbeSlot::take(live, max) else {
        return Err(failure(
            FailureCode::Unavailable,
            "earlier folder checks are still running",
        ));
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let probe = text.to_string();
    std::thread::Builder::new()
        .name("jasonshell-automation-folder-check".into())
        .spawn(move || {
            let _slot = slot;
            let _ = sender.send(check(&probe));
        })
        .map_err(|_| failure(FailureCode::Unavailable, "the folder could not be checked"))?;
    match receiver.recv_timeout(wait) {
        Ok(Ok(path)) => Ok(path),
        Ok(Err(message)) => Err(failure(FailureCode::InvalidTarget, message)),
        Err(_) => Err(failure(
            FailureCode::Unavailable,
            "the folder did not answer in time",
        )),
    }
}

/// The one process-wide gate: one mutation in flight, five CLI or voice mutations per ten seconds.
static GATE: LazyLock<MutationGate> =
    LazyLock::new(|| MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW));

pub(crate) fn gate() -> &'static MutationGate {
    &GATE
}

/// `automation_audit` records the verb and the outcome only; the line never carries an argument.
pub(crate) fn audit(line: &str) {
    tracing::info!(target: "automation_audit", "{line}");
}

/// Payload of `search:prefill-requested`.
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchPrefillRequest {
    pub query: String,
}

/// Payload of `theme:select-requested`. The renderer calls `requestShellThemeSelection`; Rust never writes the
/// themes section itself, so the renderer stays the theme authority (CAS and the unsaved-draft guard apply).
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThemeSelectRequest {
    pub id: String,
}

/// Payload of `stack-browser:open-path`: shows the folder, never pins it.
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackOpenPathRequest {
    pub path: String,
}

pub(crate) struct AppExecutor {
    app: AppHandle,
}

impl AppExecutor {
    pub(crate) fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

/// Settings are read for every request; any error means both switches off (fail closed).
pub(crate) fn current_policy(app: &AppHandle) -> AutomationPolicy {
    crate::settings::automation_settings_for_app(app)
        .map(|automation| automation.policy())
        .unwrap_or_default()
}

/// Runs one action through authorize -> gate -> execute -> audit with the production executor.
pub(crate) fn run_governed(
    app: &AppHandle,
    invoker: Invoker,
    action: &ShellAction,
    cli_flag: bool,
) -> Governed {
    let executor = AppExecutor::new(app.clone());
    let policy = || current_policy(app);
    let now = Instant::now;
    let audit_sink = |line: &str| audit(line);
    Governor {
        executor: &executor,
        policy: &policy,
        gate: gate(),
        now: &now,
        audit: &audit_sink,
    }
    .run(invoker, action, cli_flag)
}

/// A user-set hotkey fired: user present, no setting needed. Runs off the message thread; a busy gate drops the
/// press. A stale target answers `notFound` and is logged by code only.
pub(crate) fn spawn_hotkey_action(app: AppHandle, kind: ShellActionKind, target: Option<String>) {
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(action) = ShellAction::new(kind, target.as_deref()) else {
            return;
        };
        match run_governed(&app, Invoker::Hotkey, &action, false) {
            Governed::Executed(Err(failure)) => {
                tracing::debug!(code = failure.code.code(), "custom hotkey action failed");
            }
            Governed::Gated(_) | Governed::Denied(_) | Governed::Executed(Ok(_)) => {}
        }
    });
}

/// What voice did with a finished transcript. The text is read here and dropped; only a grammar label leaves.
pub(crate) fn run_voice_transcript(app: &AppHandle, transcript: &str) -> VoiceFeedback {
    let grammar = voice_grammar(app);
    let policy = current_policy(app);
    match plan_voice(&grammar, policy, transcript) {
        VoicePlan::Execute { action, display } => {
            match run_governed(app, Invoker::Voice, &action, false) {
                Governed::Executed(Ok(_)) => VoiceFeedback::Ran { label: display },
                Governed::Executed(Err(failure)) => match failure.code {
                    FailureCode::NotFound => VoiceFeedback::NoMatch,
                    FailureCode::Busy => VoiceFeedback::Busy,
                    _ => VoiceFeedback::Error,
                },
                Governed::Denied(_) => VoiceFeedback::Denied { label: display },
                Governed::Gated(_) => VoiceFeedback::Busy,
            }
        }
        VoicePlan::Feedback(feedback) => {
            if matches!(feedback, VoiceFeedback::Denied { .. }) {
                // A refused mutation is audited like a refused CLI one: verb and outcome, no arguments.
                if let VoiceMatch::Matched(intent) = grammar.match_transcript(transcript) {
                    audit(&crate::shell_action::audit_line(
                        Invoker::Voice,
                        &intent.action,
                        &crate::shell_action::AuditOutcome::Rejected(
                            crate::shell_action::Denial::VoiceMutationsDisabled.code(),
                        ),
                    ));
                }
            }
            feedback
        }
    }
}

// ---------------------------------------------------------------- catalogs

fn saved_custom_themes(app: &AppHandle) -> Vec<NamedEntry> {
    use crate::ui_state::{store_for_app, UiStateSectionName};
    let Ok(store) = store_for_app(app) else {
        return Vec::new();
    };
    let Ok(section) = store.section(UiStateSectionName::Themes) else {
        return Vec::new();
    };
    section
        .value
        .as_ref()
        .and_then(|value| value.get("customThemes"))
        .and_then(|themes| themes.as_array())
        .map(|themes| {
            themes
                .iter()
                .filter_map(|theme| {
                    let id = theme.get("id")?.as_str()?.to_string();
                    let label = theme
                        .get("label")
                        .and_then(|label| label.as_str())
                        .unwrap_or(&id)
                        .to_string();
                    Some(NamedEntry { id, label })
                })
                .take(MAX_LIST_ENTRIES)
                .collect()
        })
        .unwrap_or_default()
}

fn quick_command_entries(app: &AppHandle) -> Result<Vec<ListEntry>, String> {
    let settings = crate::settings::load_shell_settings_for_app(app)?;
    Ok(settings
        .quick_commands
        .entries
        .iter()
        .take(MAX_LIST_ENTRIES)
        .map(|entry| ListEntry {
            id: entry.id.clone(),
            label: entry.label.clone(),
        })
        .collect())
}

fn theme_entries(app: &AppHandle) -> Vec<ThemeEntry> {
    let mut themes: Vec<ThemeEntry> = crate::theme_catalog::builtin_themes()
        .iter()
        .map(|theme| ThemeEntry {
            id: theme.id.clone(),
            label: theme.label.clone(),
            custom: false,
        })
        .collect();
    themes.extend(
        saved_custom_themes(app)
            .into_iter()
            .map(|theme| ThemeEntry {
                id: theme.id,
                label: theme.label,
                custom: true,
            }),
    );
    themes
}

/// The grammar for one request, from the live Quick Command labels and the theme catalog.
fn voice_grammar(app: &AppHandle) -> Grammar {
    let quick_commands: Vec<NamedEntry> = quick_command_entries(app)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| NamedEntry {
            id: entry.id,
            label: entry.label,
        })
        .collect();
    let themes: Vec<NamedEntry> = theme_entries(app)
        .into_iter()
        .take(MAX_LIST_ENTRIES)
        .map(|theme| NamedEntry {
            id: theme.id,
            label: theme.label,
        })
        .collect();
    Grammar::build(&GrammarSource {
        quick_commands: &quick_commands,
        themes: &themes,
    })
}

/// Backs `list_hotkey_action_targets` (Settings only): ids and labels, never Quick Command bodies.
pub(crate) fn hotkey_action_targets(app: &AppHandle) -> Result<HotkeyActionTargets, String> {
    Ok(HotkeyActionTargets {
        quick_commands: quick_command_entries(app)?,
        themes: theme_entries(app),
        snap_actions: crate::window_snap::SnapAction::ALL
            .into_iter()
            .map(|action| ListEntry {
                id: action.kebab_name().to_string(),
                label: action.label().to_string(),
            })
            .collect(),
    })
}

/// A list that fits one pipe frame: entries are dropped from the end, never truncated mid-entry.
fn bounded_list<T: Serialize>(entries: Vec<T>) -> (serde_json::Value, usize) {
    let total = entries.len();
    let mut kept = Vec::with_capacity(total);
    let mut bytes = 2;
    for entry in entries {
        let size = serde_json::to_string(&entry)
            .map(|text| text.len() + 1)
            .unwrap_or(0);
        if bytes + size > MAX_LIST_JSON_BYTES {
            break;
        }
        bytes += size;
        kept.push(entry);
    }
    let shown = kept.len();
    (json!(kept), total - shown)
}

// ---------------------------------------------------------------- the executor

fn failure(code: FailureCode, message: impl Into<String>) -> ActionFailure {
    ActionFailure::new(code, message)
}

fn target_of(action: &ShellAction) -> Result<&str, ActionFailure> {
    action
        .target
        .as_deref()
        .ok_or_else(|| failure(FailureCode::InvalidTarget, "this action needs an argument"))
}

impl AppExecutor {
    fn emit_unit(
        &self,
        label: &str,
        event: &str,
        done: &str,
    ) -> Result<ActionOutput, ActionFailure> {
        self.app
            .emit_to(label, event, ())
            .map(|_| ActionOutput::message(done))
            .map_err(|_| {
                failure(
                    FailureCode::Unavailable,
                    "the interface did not receive the request",
                )
            })
    }

    fn emit_payload<S: Serialize + Clone>(
        &self,
        label: &str,
        event: &str,
        payload: S,
        done: &str,
    ) -> Result<ActionOutput, ActionFailure> {
        crate::ipc::emit::to_label(&self.app, label, event, payload)
            .map(|_| ActionOutput::message(done))
            .map_err(|_| {
                failure(
                    FailureCode::Unavailable,
                    "the interface did not receive the request",
                )
            })
    }

    fn status(&self) -> Result<ActionOutput, ActionFailure> {
        let policy = current_policy(&self.app);
        let (speech, voice_command) = crate::speech_runtime::coarse_status(&self.app);
        let status = StatusData {
            version: env!("CARGO_PKG_VERSION").to_string(),
            forwarding: crate::automation::forwarding_status().to_string(),
            mutations_enabled: policy.allow_mutations,
            voice_mutations_enabled: policy.allow_voice_mutations,
            speech: speech.to_string(),
            voice_command: voice_command.to_string(),
        };
        let data = serde_json::to_value(&status)
            .map_err(|_| failure(FailureCode::Failed, "status is unavailable"))?;
        Ok(ActionOutput::with_data("JasonShell is running", data))
    }

    fn list_quick_commands(&self) -> Result<ActionOutput, ActionFailure> {
        let entries = quick_command_entries(&self.app)
            .map_err(|_| failure(FailureCode::Unavailable, "quick commands could not be read"))?;
        let count = entries.len();
        let (data, hidden) = bounded_list(entries);
        Ok(ActionOutput::with_data(
            list_message(count, hidden, "quick command"),
            data,
        ))
    }

    fn list_themes(&self) -> Result<ActionOutput, ActionFailure> {
        let entries = theme_entries(&self.app);
        let count = entries.len();
        let (data, hidden) = bounded_list(entries);
        Ok(ActionOutput::with_data(
            list_message(count, hidden, "theme"),
            data,
        ))
    }

    fn run_quick_command(&self, id: &str) -> Result<ActionOutput, ActionFailure> {
        use crate::quick_commands::{run_for_automation, AutomationRun, AutomationRunError};
        match run_for_automation(&self.app, id) {
            Ok(AutomationRun::Started) => Ok(ActionOutput::message("quick command started")),
            Ok(AutomationRun::PanelOpenRequired { focus_inputs }) => {
                // Open-only: this is the "open the panel on this command" request, never the toggle, so an
                // already open panel is not closed and nothing was launched. The payload names the saved command
                // (`kind: "command"`, which the top bar tells apart from a banner wake) and carries one flag (open
                // its inputs form). No input value is ever in it, nor in the reply.
                let reason = if focus_inputs {
                    crate::quick_commands::OpenPanelReason::DeclaredInputs
                } else {
                    crate::quick_commands::OpenPanelReason::RuntimeInput
                };
                self.emit_payload(
                    TOP_BAR_LABEL,
                    events::QUICK_COMMAND_NOTIFICATION_OPEN_PANEL,
                    crate::quick_commands::panel_open_event_payload(id, reason),
                    "requested the Quick Commands panel; this command needs input and was not started",
                )?;
                Ok(ActionOutput::with_data(
                    "requested the Quick Commands panel; this command needs input and was not started",
                    json!({"panelOpened": true}),
                ))
            }
            Err(AutomationRunError::NotFound) => Err(failure(
                FailureCode::NotFound,
                "no quick command with that id",
            )),
            // Detail text can carry paths and arguments: the reply says only what failed, by code.
            Err(AutomationRunError::Busy(_)) => Err(failure(
                FailureCode::Busy,
                "that quick command is already running",
            )),
            Err(AutomationRunError::Failed(_)) => Err(failure(
                FailureCode::Failed,
                "the quick command could not be started",
            )),
        }
    }

    fn stop_quick_command(&self, id: &str) -> Result<ActionOutput, ActionFailure> {
        use crate::quick_commands::{stop_for_automation, AutomationRunError};
        match stop_for_automation(&self.app, id) {
            Ok(()) => Ok(ActionOutput::message("quick command stop requested")),
            Err(AutomationRunError::NotFound) => Err(failure(
                FailureCode::NotFound,
                "that quick command has no active run",
            )),
            Err(AutomationRunError::Busy(_)) => {
                Err(failure(FailureCode::Busy, "that quick command is busy"))
            }
            Err(AutomationRunError::Failed(_)) => Err(failure(
                FailureCode::Failed,
                "the quick command could not be stopped",
            )),
        }
    }

    fn set_theme(&self, id: &str) -> Result<ActionOutput, ActionFailure> {
        let custom: Vec<String> = saved_custom_themes(&self.app)
            .into_iter()
            .map(|theme| theme.id)
            .collect();
        if !crate::theme_catalog::is_known_theme(id, &custom) {
            return Err(failure(FailureCode::NotFound, "no theme with that id"));
        }
        self.emit_payload(
            TOP_BAR_LABEL,
            events::THEME_SELECT_REQUESTED,
            ThemeSelectRequest { id: id.to_string() },
            "theme change requested",
        )
    }

    fn snap_window(&self, name: &str) -> Result<ActionOutput, ActionFailure> {
        let Some(action) = crate::window_snap::SnapAction::from_kebab(name) else {
            return Err(failure(FailureCode::InvalidTarget, "unknown window layout"));
        };
        snap_foreground(action)
    }

    fn open_stack(&self, text: &str) -> Result<ActionOutput, ActionFailure> {
        let path = probe_folder(
            text,
            FOLDER_CHECK_WAIT,
            resolve_existing_directory,
            &LIVE_FOLDER_PROBES,
            MAX_LIVE_FOLDER_PROBES,
        )?;
        self.emit_payload(
            TOP_BAR_LABEL,
            events::STACK_BROWSER_OPEN_PATH,
            StackOpenPathRequest {
                path: path.to_string_lossy().into_owned(),
            },
            "stack browser requested",
        )
    }

    #[cfg(windows)]
    fn start_snip(&self) -> Result<ActionOutput, ActionFailure> {
        let runtime = self
            .app
            .try_state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
            .ok_or_else(|| failure(FailureCode::Unavailable, "snipping is not ready"))?
            .inner()
            .clone();
        let ticket = runtime
            .reserve_native_start()
            .map_err(|_| failure(FailureCode::Busy, "a snip is already starting"))?;
        tauri::async_runtime::spawn_blocking(move || {
            let _ = runtime.run_native_start(ticket);
        });
        Ok(ActionOutput::message("snip requested"))
    }

    #[cfg(not(windows))]
    fn start_snip(&self) -> Result<ActionOutput, ActionFailure> {
        Err(failure(
            FailureCode::Unavailable,
            "snipping is only supported on Windows",
        ))
    }
}

fn list_message(total: usize, hidden: usize, noun: &str) -> String {
    if hidden == 0 {
        format!("{total} {noun}s")
    } else {
        format!("{total} {noun}s (showing {})", total - hidden)
    }
}

#[cfg(windows)]
fn snap_foreground(action: crate::window_snap::SnapAction) -> Result<ActionOutput, ActionFailure> {
    use crate::window_snap::{IdentityError, SnapError, SnapExecError};
    crate::window_snap::snap_foreground_window(action)
        .map(|_| ActionOutput::message("window arranged"))
        .map_err(|error| match error {
            SnapExecError::Identity(IdentityError::Gone) => {
                failure(FailureCode::Unavailable, "there is no window to arrange")
            }
            SnapExecError::Identity(IdentityError::Changed) => {
                failure(FailureCode::Failed, "the window changed; try again")
            }
            SnapExecError::Refused(reason) => failure(FailureCode::Unavailable, reason.message()),
            SnapExecError::Plan(SnapError::BelowMinimumSize { .. }) => {
                failure(FailureCode::Failed, "that window cannot be made that small")
            }
            SnapExecError::Plan(SnapError::EmptyWorkArea) => failure(
                FailureCode::Failed,
                "the screen area is too small for that layout",
            ),
            SnapExecError::Native(_) => {
                failure(FailureCode::Failed, "the window could not be moved")
            }
        })
}

#[cfg(not(windows))]
fn snap_foreground(_action: crate::window_snap::SnapAction) -> Result<ActionOutput, ActionFailure> {
    Err(failure(
        FailureCode::Unavailable,
        "window actions are only supported on Windows",
    ))
}

fn set_volume(app: &tauri::AppHandle, text: &str) -> Result<ActionOutput, ActionFailure> {
    let percent: u8 = text.parse().map_err(|_| {
        failure(
            FailureCode::InvalidTarget,
            "the volume is a whole number from 0 to 100",
        )
    })?;
    crate::audio::set_master_volume_percent(app, percent)
        .map(|_| ActionOutput::message(format!("volume set to {percent}")))
        .map_err(|_| failure(FailureCode::Unavailable, "audio output is unavailable"))
}

fn set_mute(app: &tauri::AppHandle, mode: &str) -> Result<ActionOutput, ActionFailure> {
    let requested = match mode {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    crate::audio::set_master_mute(app, requested)
        .map(|muted| ActionOutput::message(if muted { "muted" } else { "unmuted" }))
        .map_err(|_| failure(FailureCode::Unavailable, "audio output is unavailable"))
}

impl ShellExecutor for AppExecutor {
    fn execute(&self, action: &ShellAction) -> Result<ActionOutput, ActionFailure> {
        let _admission = crate::graceful_exit::admit_mutation(&self.app)
            .map_err(|_| failure(FailureCode::Exiting, "JasonShell is exiting"))?;
        match action.kind {
            ShellActionKind::Status => self.status(),
            ShellActionKind::ListQuickCommands => self.list_quick_commands(),
            ShellActionKind::ListThemes => self.list_themes(),
            ShellActionKind::Providers => Ok(ActionOutput::message(BUILTIN_PROVIDERS)),
            ShellActionKind::ShowSearch => self.emit_unit(
                TOP_BAR_LABEL,
                events::SEARCH_TOGGLE_CENTERED,
                "search toggled",
            ),
            ShellActionKind::ToggleTerminal => self.emit_unit(
                TOP_BAR_LABEL,
                events::TERMINAL_TOGGLE_PANEL,
                "terminal toggled",
            ),
            ShellActionKind::ToggleStackBrowser => self.emit_unit(
                TOP_BAR_LABEL,
                events::STACK_BROWSER_TOGGLE,
                "stack browser toggled",
            ),
            ShellActionKind::ToggleQuickCommands => self.emit_unit(
                TOP_BAR_LABEL,
                events::QUICK_COMMANDS_TOGGLE,
                "quick commands toggled",
            ),
            ShellActionKind::ShowSettings => self.emit_unit(
                TOP_BAR_LABEL,
                events::SETTINGS_OPEN_REQUESTED,
                "settings requested",
            ),
            ShellActionKind::ShowProcessManager => self.emit_unit(
                TOP_BAR_LABEL,
                events::PROCESS_MANAGER_OPEN_REQUESTED,
                "process manager requested",
            ),
            ShellActionKind::StartSnip => self.start_snip(),
            ShellActionKind::SearchQuery => self.emit_payload(
                TOP_BAR_LABEL,
                events::SEARCH_PREFILL_REQUESTED,
                SearchPrefillRequest {
                    query: target_of(action)?.to_string(),
                },
                "search opened",
            ),
            ShellActionKind::RunQuickCommand => self.run_quick_command(target_of(action)?),
            ShellActionKind::StopQuickCommand => self.stop_quick_command(target_of(action)?),
            ShellActionKind::SetVolume => set_volume(&self.app, target_of(action)?),
            ShellActionKind::SetMute => set_mute(&self.app, target_of(action)?),
            ShellActionKind::SetTheme => self.set_theme(target_of(action)?),
            ShellActionKind::SnapWindow => self.snap_window(target_of(action)?),
            ShellActionKind::ToggleSpeech => {
                crate::speech_runtime::toggle_dictation_from_native(&self.app)
                    .map(|_| ActionOutput::message("speech toggled"))
                    .map_err(|message| failure(FailureCode::Busy, message))
            }
            ShellActionKind::OpenStack => self.open_stack(target_of(action)?),
            ShellActionKind::ToggleVoiceCommand => {
                use crate::speech_runtime::VoiceToggle;
                match crate::speech_runtime::toggle_voice_command(&self.app) {
                    VoiceToggle::Listening => Ok(ActionOutput::message("voice command listening")),
                    VoiceToggle::Stopping => Ok(ActionOutput::message("voice command processing")),
                    VoiceToggle::Busy(message) => Err(failure(FailureCode::Busy, message)),
                    VoiceToggle::Unavailable(message) => {
                        Err(failure(FailureCode::Unavailable, message))
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn blocked_folder_probes_are_capped_and_the_slot_returns_when_the_thread_ends() {
        static LIVE: AtomicUsize = AtomicUsize::new(0);
        let (release, gate) = mpsc::channel::<()>();
        let gate = std::sync::Arc::new(std::sync::Mutex::new(gate));
        let blocked = |gate: std::sync::Arc<std::sync::Mutex<mpsc::Receiver<()>>>| {
            move |_: &str| {
                let _ = gate.lock().unwrap().recv();
                Ok(std::path::PathBuf::from("C:\\"))
            }
        };
        // Two probes block: each caller times out but the thread, and its slot, stay alive.
        for _ in 0..2 {
            let error = probe_folder(
                "C:\\x",
                Duration::from_millis(30),
                blocked(gate.clone()),
                &LIVE,
                2,
            )
            .unwrap_err();
            assert_eq!(error.code, FailureCode::Unavailable);
        }
        assert_eq!(LIVE.load(Ordering::Acquire), 2);
        // At the cap nothing is spawned and the check never runs.
        let error = probe_folder(
            "C:\\x",
            Duration::from_millis(30),
            |_: &str| -> Result<std::path::PathBuf, String> { panic!("must not run at the cap") },
            &LIVE,
            2,
        )
        .unwrap_err();
        assert_eq!(error.code, FailureCode::Unavailable);
        assert_eq!(LIVE.load(Ordering::Acquire), 2);
        // Releasing the blocked threads frees the slots only when they really end.
        drop(release);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while LIVE.load(Ordering::Acquire) != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "slots were not released"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let path = probe_folder(
            "C:\\x",
            Duration::from_secs(5),
            |_: &str| Ok(std::path::PathBuf::from("C:\\x")),
            &LIVE,
            2,
        )
        .unwrap();
        assert_eq!(path, std::path::PathBuf::from("C:\\x"));
    }
}
