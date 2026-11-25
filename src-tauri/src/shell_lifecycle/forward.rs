//! Gate and dispatcher for argv forwarded by a second launch.
//!
//! Gate order (contract B): parse -> workspace/destructive refusal -> `authorize` (flag, then the persisted
//! setting) -> (mutations only) `MutationGate::admit` -> `ShellExecutor::execute` -> audit. Denials happen before
//! the gate, so a rejected request never spends the rate limit. Nothing from argv is ever executed or
//! interpreted as a command: a verb is a `ShellAction` whose target was validated at parse time.

use super::single_instance::{ClientHandler, ClientInfo, Reply, ReplyStatus};
use crate::automation::{self, CliCommand};
use crate::graceful_exit::ExitRequest;
use crate::installer_exit::{self, RejectReason, ServerContext, ServerDecision};
use crate::shell_action::{FailureCode, Governed, Governor};
use std::sync::Arc;

pub const HELP_TEXT: &str =
    "JasonShell is a Windows shell companion. Run with no arguments to start it.\n\
When JasonShell is already running, extra arguments are forwarded to it:\n\
  jason-shell --allow-local-automation [--json] <command>\n\
Read-only and UI navigation (the flag is enough):\n\
  status                      running state as JSON (version, switches, speech)\n\
  quick-commands list         ids and labels of the Quick Commands\n\
  themes list                 ids and labels of the themes\n\
  providers [list]            list built-in search providers\n\
  search                      toggle centered Search\n\
  search query <text>         open Search with the text typed in (quote the text)\n\
  terminal                    toggle the terminal panel\n\
  stack                       toggle the Stack Browser\n\
  quick-commands              toggle the Quick Commands panel\n\
  settings                    open Settings\n\
  process-manager             open the Process Manager\n\
  snip                        start a screen snip\n\
Changes (the flag AND 'Allow automation to make changes' in Settings > Automation, off by default):\n\
  quick-command run <id>      run a saved Quick Command (input prompts open the panel)\n\
  quick-command stop <id>     stop its active run\n\
  audio volume <0-100>        set the master volume\n\
  audio mute <on|off|toggle>  mute or unmute\n\
  theme set <id>              switch theme\n\
  window <layout>             arrange the foreground window: left, right, top, bottom, top-left,\n\
                              top-right, bottom-left, bottom-right, left-third, center-third,\n\
                              right-third, left-two-thirds, right-two-thirds, maximize, center, restore\n\
                              (from a terminal that is the terminal running this command)\n\
  speech toggle               start or stop dictation (pastes into the foreground window)\n\
  stack open <folder>         show an existing local folder in the Stack Browser\n\
  voice                       start or stop voice command mode\n\
At most 5 changes per 10 seconds, one at a time. --json prints one JSON line:\n\
  {\"v\":1,\"ok\":true,\"status\":\"accepted\",\"code\":\"ok\",\"message\":\"...\",\"data\":...}\n\
Workspace activation and deletion are not accepted over forwarding.\n\
Exit codes: 0 accepted, 2 rejected, 3 error or timeout, 4 running instance unreachable.";

const MAX_REJECTION_CHARS: usize = 300;

/// Everything one forwarded request needs; tests inject a fake executor, a clock and an audit sink.
pub type ForwardEnv<'a> = Governor<'a>;

fn rejected(code: &str, message: impl AsRef<str>) -> Reply {
    Reply::new(
        ReplyStatus::Rejected,
        message
            .as_ref()
            .chars()
            .take(MAX_REJECTION_CHARS)
            .collect::<String>(),
    )
    .with_code(code)
}

pub fn handle_cli_argv(env: &ForwardEnv<'_>, argv: Vec<String>) -> Reply {
    if argv.is_empty() {
        // A bare second launch: nothing to dispatch. Benign no-op, logged.
        eprintln!("second launch without arguments ignored; JasonShell is already running");
        return Reply::new(ReplyStatus::Accepted, "JasonShell is already running.").with_code("ok");
    }
    let invocation = match automation::parse_cli_invocation(&argv) {
        Ok(invocation) => invocation,
        Err(message) => return rejected("invalidArguments", message),
    };
    let action = match invocation.command {
        CliCommand::Help => return Reply::new(ReplyStatus::Accepted, HELP_TEXT).with_code("ok"),
        CliCommand::Workspace(workspace) => {
            let level = automation::security_level_of(&workspace.kind);
            return rejected(
                "notForwardable",
                format!(
                    "rejected: {} actions are not accepted over single-instance forwarding; use the JasonShell interface",
                    level_name(&level)
                ),
            );
        }
        CliCommand::Shell(action) => action,
    };
    match env.run(
        crate::shell_action::Invoker::Cli,
        &action,
        invocation.flags.allow_local_automation,
    ) {
        Governed::Denied(denial) => rejected(denial.code(), denial.message()),
        Governed::Gated(gate) => match gate {
            crate::shell_action::GateDenial::Busy => rejected(
                gate.code(),
                "another automation change is still running; try again in a moment",
            ),
            crate::shell_action::GateDenial::RateLimited { retry_after } => rejected(
                gate.code(),
                format!(
                    "too many automation changes; retry in {} s",
                    retry_after.as_secs() + 1
                ),
            ),
        },
        Governed::Executed(Ok(output)) => {
            let reply = Reply::new(ReplyStatus::Accepted, output.message).with_code("ok");
            match output.data {
                Some(data) => reply.with_data(data),
                None => reply,
            }
        }
        Governed::Executed(Err(failure)) => {
            let status = match failure.code {
                FailureCode::NotFound | FailureCode::InvalidTarget => ReplyStatus::Rejected,
                FailureCode::Exiting => ReplyStatus::Exiting,
                FailureCode::Unavailable | FailureCode::Busy | FailureCode::Failed => {
                    ReplyStatus::Error
                }
            };
            Reply::new(status, failure.message).with_code(failure.code.code())
        }
    }
}

fn level_name(level: &automation::AutomationSecurityLevel) -> &'static str {
    use automation::AutomationSecurityLevel;
    match level {
        AutomationSecurityLevel::Mutating => "mutating",
        AutomationSecurityLevel::Destructive => "destructive",
    }
}

/// Once exit is accepted the instance answers `Exiting` instead of dispatching, so a relaunch waits for the
/// instance mutex and becomes the primary itself. Nothing runs, is audited or spends the rate limit.
pub fn handle_cli_argv_unless_exiting(
    exiting: bool,
    env: &ForwardEnv<'_>,
    argv: Vec<String>,
) -> Reply {
    if exiting {
        return Reply::new(ReplyStatus::Exiting, "JasonShell is exiting.").with_code("exiting");
    }
    handle_cli_argv(env, argv)
}

/// Client-side presentation of a reply: one JSON line with the fixed envelope, or the sanitized message (and the
/// compact data on the next line). The server's decision never depends on it, and the text is untrusted.
pub fn render_client_output(reply: &Reply, json: bool) -> String {
    if json {
        let code = reply.code.clone().unwrap_or_else(|| {
            match reply.status {
                ReplyStatus::Accepted => "ok",
                ReplyStatus::Rejected => "rejected",
                ReplyStatus::Error => "error",
                ReplyStatus::Exiting => "exiting",
            }
            .to_string()
        });
        let status = match reply.status {
            ReplyStatus::Accepted => "accepted",
            ReplyStatus::Rejected => "rejected",
            ReplyStatus::Error => "error",
            ReplyStatus::Exiting => "exiting",
        };
        return serde_json::json!({
            "v": 1,
            "ok": reply.status == ReplyStatus::Accepted,
            "status": status,
            "code": code,
            "message": reply.message,
            "data": reply.data,
        })
        .to_string();
    }
    let mut text = super::single_instance::sanitize_message(&reply.message);
    if let Some(data) = &reply.data {
        if !data.is_null() {
            text.push('\n');
            text.push_str(&data.to_string());
        }
    }
    text
}

/// Whether the invocation asked for `--json`: the exact flag only.
pub fn wants_json(argv: &[String]) -> bool {
    argv.iter().any(|arg| arg == "--json")
}

/// The installer's confirmed exit request (`installer_exit`), decided from the shape of the request and from the
/// client identity the pipe server read from the OS. It is its own security level, outside the automation taxonomy:
/// it can only end the shell through the graceful exit, and it never reaches `handle_cli_argv`.
pub fn handle_installer_exit_request(
    argv: &[String],
    client: ClientInfo,
    exit_in_progress: bool,
    begin_exit: impl FnOnce() -> Result<ExitRequest, String>,
) -> Reply {
    let context = ServerContext {
        exit_in_progress,
        client_is_same_image: client.image_matches,
    };
    match installer_exit::decide_server(argv, &context) {
        ServerDecision::BeginGracefulExit => match begin_exit() {
            Ok(ExitRequest::Accepted) => {
                Reply::new(ReplyStatus::Accepted, "JasonShell is exiting.")
            }
            Ok(ExitRequest::AlreadyAccepted) => {
                Reply::new(ReplyStatus::Exiting, "JasonShell is already exiting.")
            }
            Err(_) => Reply::new(ReplyStatus::Error, "the exit request could not be started"),
        },
        ServerDecision::AlreadyExiting => {
            Reply::new(ReplyStatus::Exiting, "JasonShell is already exiting.")
        }
        ServerDecision::Reject(reason) => Reply::new(
            ReplyStatus::Rejected,
            match reason {
                RejectReason::BadShape => "rejected: malformed installer exit request",
                RejectReason::NotConfirmed => {
                    "rejected: the installer exit request was not confirmed"
                }
                RejectReason::ClientUnknown => {
                    "rejected: the requesting process could not be identified"
                }
                RejectReason::ForeignClient => {
                    "rejected: the requesting process is not this JasonShell"
                }
            },
        ),
    }
}

pub fn app_handler(app: tauri::AppHandle) -> Arc<ClientHandler> {
    let executor = crate::shell_executor::AppExecutor::new(app.clone());
    Arc::new(move |argv, client| {
        let exiting = crate::graceful_exit::is_exit_accepted(&app);
        if installer_exit::is_wire_request(&argv) {
            return handle_installer_exit_request(&argv, client, exiting, || {
                crate::graceful_exit::request_exit_for_installer(&app)
            });
        }
        let policy = || crate::shell_executor::current_policy(&app);
        let now = std::time::Instant::now;
        let audit = |line: &str| crate::shell_executor::audit(line);
        let env = ForwardEnv {
            executor: &executor,
            policy: &policy,
            gate: crate::shell_executor::gate(),
            now: &now,
            audit: &audit,
        };
        handle_cli_argv_unless_exiting(exiting, &env, argv)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_action::{
        ActionFailure, ActionOutput, AutomationPolicy, MutationGate, ShellAction, ShellActionKind,
        ShellExecutor, MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW,
    };
    use std::sync::Mutex;
    use std::time::Instant;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<ShellActionKind>>);

    impl ShellExecutor for Recorder {
        fn execute(&self, action: &ShellAction) -> Result<ActionOutput, ActionFailure> {
            self.0.lock().unwrap().push(action.kind);
            Ok(ActionOutput::message(format!("ran {:?}", action.kind)))
        }
    }

    fn argv(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    const OPT_IN: &str = automation::LOCAL_AUTOMATION_OPT_IN_FLAG;

    fn run(sink: &dyn ShellExecutor, exiting: bool, argv: Vec<String>) -> Reply {
        let gate = MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW);
        let policy = AutomationPolicy::default;
        let now = Instant::now;
        let audit = |_: &str| {};
        let env = ForwardEnv {
            executor: sink,
            policy: &policy,
            gate: &gate,
            now: &now,
            audit: &audit,
        };
        handle_cli_argv_unless_exiting(exiting, &env, argv)
    }

    #[test]
    fn every_ui_navigation_verb_is_dispatched_with_opt_in() {
        let cases = [
            ("search", ShellActionKind::ShowSearch),
            ("providers", ShellActionKind::Providers),
            ("terminal", ShellActionKind::ToggleTerminal),
            ("stack", ShellActionKind::ToggleStackBrowser),
            ("quick-commands", ShellActionKind::ToggleQuickCommands),
            ("settings", ShellActionKind::ShowSettings),
            ("process-manager", ShellActionKind::ShowProcessManager),
            ("snip", ShellActionKind::StartSnip),
        ];
        for (verb, expected) in cases {
            let sink = Recorder::default();
            let reply = run(&sink, false, argv(&[OPT_IN, verb]));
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
        let reply = run(&sink, false, argv(&["terminal", OPT_IN]));
        assert_eq!(reply.status, ReplyStatus::Accepted);
    }

    #[test]
    fn without_the_explicit_opt_in_nothing_is_dispatched() {
        for verb in ["search", "terminal", "snip", "settings"] {
            let sink = Recorder::default();
            let reply = run(&sink, false, argv(&[verb]));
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
            let reply = run(&sink, false, args.clone());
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
            let reply = run(&sink, false, args.clone());
            assert_eq!(reply.status, ReplyStatus::Rejected, "{args:?}");
            assert!(sink.0.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn an_exiting_instance_answers_exiting_and_dispatches_nothing() {
        let sink = Recorder::default();
        let reply = run(&sink, true, argv(&[OPT_IN, "search"]));
        assert_eq!(reply.status, ReplyStatus::Exiting);
        assert!(sink.0.lock().unwrap().is_empty());
        let live = run(&sink, false, argv(&[OPT_IN, "search"]));
        assert_eq!(live.status, ReplyStatus::Accepted);
    }

    #[test]
    fn bare_second_launch_is_an_accepted_noop() {
        let sink = Recorder::default();
        let reply = run(&sink, false, Vec::new());
        assert_eq!(reply.status, ReplyStatus::Accepted);
        assert!(reply.message.contains("already running"));
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[test]
    fn executor_failure_is_reported_as_an_error_not_a_rejection() {
        struct Failing;
        impl ShellExecutor for Failing {
            fn execute(&self, _: &ShellAction) -> Result<ActionOutput, ActionFailure> {
                Err(ActionFailure::new(
                    FailureCode::Failed,
                    "JasonShell is exiting",
                ))
            }
        }
        let reply = run(&Failing, false, argv(&[OPT_IN, "search"]));
        assert_eq!(reply.status, ReplyStatus::Error);
        assert_eq!(reply.message, "JasonShell is exiting");
    }
}

#[cfg(test)]
#[path = "forward_tier3_tests.rs"]
mod tier3_tests;
