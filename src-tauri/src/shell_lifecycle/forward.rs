//! Gate and dispatcher for argv forwarded by a second launch.
//!
//! The existing `automation` parser and validator are the gate: forwarded argv
//! must parse, must be allowed over forwarding (read-only and UI-navigation
//! verbs only) and must pass `validate_request` (explicit local opt-in). A
//! passing request is dispatched through the same event/panel paths the global
//! hotkeys use; nothing from argv is ever executed or interpreted as a command.

use super::single_instance::{Handler, Reply, ReplyStatus};
use crate::automation::{self, AutomationActionKind, AutomationSecurityLevel, AutomationSource};
use std::sync::Arc;

pub const HELP_TEXT: &str =
    "JasonShell is a Windows shell companion. Run with no arguments to start it.\n\
When JasonShell is already running, extra arguments are forwarded to it:\n\
  jason-shell --allow-local-automation <command>\n\
Commands (read-only and UI navigation):\n\
  search            toggle centered Search\n\
  providers [list]  list built-in search providers\n\
  terminal          toggle the terminal panel\n\
  stack             toggle the Stack Browser\n\
  quick-commands    toggle the Quick Commands panel\n\
  settings          open Settings\n\
  process-manager   open the Process Manager\n\
  snip              start a screen snip\n\
Workspace activation and deletion are not accepted over forwarding.\n\
Exit codes: 0 accepted, 2 rejected, 3 error or timeout, 4 running instance unreachable.";

const BUILTIN_PROVIDERS: &str =
    "apps, bookmarks, calculator, everything, files, open-windows, quick-commands, settings, web";

/// The side effects a validated action may have. Production routes to Tauri
/// events and panels; tests record the calls.
pub trait ActionSink {
    fn run(&self, kind: &AutomationActionKind) -> Result<String, String>;
}

pub fn handle_argv(sink: &dyn ActionSink, argv: Vec<String>) -> Reply {
    if argv.is_empty() {
        // A bare second launch: nothing to dispatch. Benign no-op, logged.
        eprintln!("second launch without arguments ignored; JasonShell is already running");
        return Reply::new(ReplyStatus::Accepted, "JasonShell is already running.");
    }
    let mut request = match automation::parse_cli_args(&argv) {
        Ok(request) => request,
        Err(message) => return Reply::new(ReplyStatus::Rejected, message),
    };
    let level = automation::security_level_of(&request.action.kind);
    if !automation::is_forwardable(&level) {
        return Reply::new(
            ReplyStatus::Rejected,
            format!(
                "rejected: {} actions are not accepted over single-instance forwarding; use the JasonShell interface",
                level_name(&level)
            ),
        );
    }
    request.source = AutomationSource::SingleInstanceForward;
    if let Err(message) = automation::validate_request(&request) {
        return Reply::new(ReplyStatus::Rejected, message);
    }
    match sink.run(&request.action.kind) {
        Ok(message) => Reply::new(ReplyStatus::Accepted, message),
        Err(message) => Reply::new(ReplyStatus::Error, message),
    }
}

fn level_name(level: &AutomationSecurityLevel) -> &'static str {
    match level {
        AutomationSecurityLevel::ReadOnly => "read-only",
        AutomationSecurityLevel::UiNavigation => "UI-navigation",
        AutomationSecurityLevel::Mutating => "mutating",
        AutomationSecurityLevel::Destructive => "destructive",
    }
}

/// Production sink: the same events and native entry points the hotkeys use.
pub struct AppSink(pub tauri::AppHandle);

impl ActionSink for AppSink {
    fn run(&self, kind: &AutomationActionKind) -> Result<String, String> {
        use crate::contracts::events;
        use crate::shell_windows::{BOTTOM_BAR_LABEL, TOP_BAR_LABEL};
        use tauri::Emitter;

        let app = &self.0;
        let _admission = crate::graceful_exit::admit_mutation(app)?;
        let emit = |label: &str, event: &str, done: &str| -> Result<String, String> {
            app.emit_to(label, event, ())
                .map(|_| done.to_string())
                .map_err(|error| error.to_string())
        };
        match kind {
            AutomationActionKind::Help => Ok(HELP_TEXT.to_string()),
            AutomationActionKind::ListProviders => Ok(BUILTIN_PROVIDERS.to_string()),
            AutomationActionKind::ShowSearch => emit(
                TOP_BAR_LABEL,
                events::SEARCH_TOGGLE_CENTERED,
                "search toggled",
            ),
            AutomationActionKind::ToggleTerminal => emit(
                TOP_BAR_LABEL,
                events::TERMINAL_TOGGLE_PANEL,
                "terminal toggled",
            ),
            AutomationActionKind::ToggleStackBrowser => emit(
                TOP_BAR_LABEL,
                events::STACK_BROWSER_TOGGLE,
                "stack browser toggled",
            ),
            AutomationActionKind::ToggleQuickCommands => emit(
                TOP_BAR_LABEL,
                events::QUICK_COMMANDS_TOGGLE,
                "quick commands toggled",
            ),
            AutomationActionKind::ShowSettings => emit(
                TOP_BAR_LABEL,
                events::SETTINGS_OPEN_REQUESTED,
                "settings requested",
            ),
            AutomationActionKind::ShowProcessManager => emit(
                BOTTOM_BAR_LABEL,
                events::PROCESS_MANAGER_OPEN_REQUESTED,
                "process manager requested",
            ),
            AutomationActionKind::StartSnip => {
                use tauri::Manager;
                let runtime = app
                    .try_state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
                    .ok_or_else(|| "snipping is not ready".to_string())?
                    .inner()
                    .clone();
                let ticket = runtime
                    .reserve_native_start()
                    .map_err(|_| "a snip is already starting".to_string())?;
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = runtime.run_native_start(ticket);
                });
                Ok("snip requested".to_string())
            }
            AutomationActionKind::ActivateWorkspace | AutomationActionKind::DeleteWorkspace => {
                Err("workspace actions are not accepted over forwarding".to_string())
            }
        }
    }
}

/// Once exit is accepted the instance answers `Exiting` instead of dispatching,
/// so a relaunch waits for the instance mutex and becomes the primary itself.
pub fn handle_argv_unless_exiting(
    exiting: bool,
    sink: &dyn ActionSink,
    argv: Vec<String>,
) -> Reply {
    if exiting {
        return Reply::new(ReplyStatus::Exiting, "JasonShell is exiting.");
    }
    handle_argv(sink, argv)
}

pub fn app_handler(app: tauri::AppHandle) -> Arc<Handler> {
    let sink = AppSink(app.clone());
    Arc::new(move |argv| {
        handle_argv_unless_exiting(crate::graceful_exit::is_exit_accepted(&app), &sink, argv)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<AutomationActionKind>>);

    impl ActionSink for Recorder {
        fn run(&self, kind: &AutomationActionKind) -> Result<String, String> {
            self.0.lock().unwrap().push(kind.clone());
            Ok(format!("ran {kind:?}"))
        }
    }

    fn argv(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    const OPT_IN: &str = automation::LOCAL_AUTOMATION_OPT_IN_FLAG;

    #[test]
    fn every_ui_navigation_verb_is_dispatched_with_opt_in() {
        let cases = [
            ("search", AutomationActionKind::ShowSearch),
            ("providers", AutomationActionKind::ListProviders),
            ("terminal", AutomationActionKind::ToggleTerminal),
            ("stack", AutomationActionKind::ToggleStackBrowser),
            ("quick-commands", AutomationActionKind::ToggleQuickCommands),
            ("settings", AutomationActionKind::ShowSettings),
            ("process-manager", AutomationActionKind::ShowProcessManager),
            ("snip", AutomationActionKind::StartSnip),
        ];
        for (verb, expected) in cases {
            let sink = Recorder::default();
            let reply = handle_argv(&sink, argv(&[OPT_IN, verb]));
            assert_eq!(
                reply.status,
                ReplyStatus::Accepted,
                "{verb}: {}",
                reply.message
            );
            assert_eq!(*sink.0.lock().unwrap(), vec![expected], "{verb}");
        }
    }

    #[test]
    fn flag_position_does_not_matter_for_the_opt_in() {
        let sink = Recorder::default();
        let reply = handle_argv(&sink, argv(&["terminal", OPT_IN]));
        assert_eq!(reply.status, ReplyStatus::Accepted);
    }

    #[test]
    fn without_the_explicit_opt_in_nothing_is_dispatched() {
        for verb in ["search", "terminal", "snip", "settings"] {
            let sink = Recorder::default();
            let reply = handle_argv(&sink, argv(&[verb]));
            assert_eq!(reply.status, ReplyStatus::Rejected, "{verb}");
            assert!(
                reply.message.contains("explicitly enabled"),
                "{}",
                reply.message
            );
            assert!(sink.0.lock().unwrap().is_empty(), "{verb} must not run");
        }
    }

    #[test]
    fn mutating_and_destructive_verbs_are_rejected_even_with_every_flag() {
        for args in [
            argv(&[OPT_IN, "workspace", "activate", "main"]),
            argv(&[OPT_IN, "--user-present", "workspace", "activate", "main"]),
            argv(&[
                OPT_IN,
                "--user-present",
                "--authenticated",
                "workspace",
                "delete",
                "main",
                "--confirm",
                "delete-workspace:main",
            ]),
        ] {
            let sink = Recorder::default();
            let reply = handle_argv(&sink, args.clone());
            assert_eq!(reply.status, ReplyStatus::Rejected, "{args:?}");
            assert!(
                reply
                    .message
                    .contains("not accepted over single-instance forwarding"),
                "{}",
                reply.message
            );
            assert!(sink.0.lock().unwrap().is_empty(), "{args:?}");
        }
    }

    #[test]
    fn unknown_commands_flags_and_shell_metacharacters_are_rejected() {
        for args in [
            argv(&[OPT_IN, "format-disk"]),
            argv(&[OPT_IN, "search", "extra"]),
            argv(&[OPT_IN, "--run", "cmd.exe"]),
            argv(&[OPT_IN, "terminal", "&", "calc"]),
            argv(&[OPT_IN]),
        ] {
            let sink = Recorder::default();
            let reply = handle_argv(&sink, args.clone());
            assert_eq!(reply.status, ReplyStatus::Rejected, "{args:?}");
            assert!(sink.0.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn an_exiting_instance_answers_exiting_and_dispatches_nothing() {
        let sink = Recorder::default();
        let reply = handle_argv_unless_exiting(true, &sink, argv(&[OPT_IN, "search"]));
        assert_eq!(reply.status, ReplyStatus::Exiting);
        assert!(sink.0.lock().unwrap().is_empty());
        let live = handle_argv_unless_exiting(false, &sink, argv(&[OPT_IN, "search"]));
        assert_eq!(live.status, ReplyStatus::Accepted);
    }

    #[test]
    fn bare_second_launch_is_an_accepted_noop() {
        let sink = Recorder::default();
        let reply = handle_argv(&sink, Vec::new());
        assert_eq!(reply.status, ReplyStatus::Accepted);
        assert!(reply.message.contains("already running"));
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[test]
    fn sink_failure_is_reported_as_an_error_not_a_rejection() {
        struct Failing;
        impl ActionSink for Failing {
            fn run(&self, _: &AutomationActionKind) -> Result<String, String> {
                Err("JasonShell is exiting".into())
            }
        }
        let reply = handle_argv(&Failing, argv(&[OPT_IN, "search"]));
        assert_eq!(reply.status, ReplyStatus::Error);
        assert_eq!(reply.message, "JasonShell is exiting");
    }

    #[test]
    fn forwarded_requests_are_marked_as_single_instance_forwards() {
        // The gate must not leave a forwarded request labelled as a local CLI one.
        let mut request = automation::parse_cli_args(&argv(&[OPT_IN, "search"])).unwrap();
        assert_eq!(request.source, AutomationSource::LocalCli);
        request.source = AutomationSource::SingleInstanceForward;
        assert!(automation::validate_request(&request).is_ok());
    }
}
