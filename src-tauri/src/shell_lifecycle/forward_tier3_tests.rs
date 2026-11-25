//! Tier 3 item 4 (B) RED tests: the pipe/forward seam for CLI mutations.
//!
//! UNWIRED on purpose. Wire at the bottom of `forward.rs`:
//!   `#[cfg(test)] #[path = "forward_tier3_tests.rs"] mod tier3_tests;`
//! Required API (contract B):
//!   `ForwardEnv { executor: &dyn ShellExecutor, policy: &dyn Fn() -> AutomationPolicy, gate: &MutationGate,
//!                 now: &dyn Fn() -> Instant, audit: &dyn Fn(&str) }`
//!   `handle_cli_argv(&ForwardEnv, Vec<String>) -> Reply`, `handle_cli_argv_unless_exiting(bool, &ForwardEnv, Vec<String>)`,
//!   `render_client_output(&Reply, json: bool) -> String`, `wants_json(&[String]) -> bool`,
//!   `Reply { v, status, message, code: Option<String>, data: Option<serde_json::Value> }` (+ `with_code`, `with_data`).
//! The old `ActionSink`/`handle_argv` tests migrate to this seam; `ShellExecutor` replaces `ActionSink`.

use super::*;
use crate::shell_action::{
    ActionFailure, ActionOutput, AutomationPolicy, FailureCode, MutationGate, ShellAction,
    ShellActionKind, ShellExecutor, MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FLAG: &str = automation::LOCAL_AUTOMATION_OPT_IN_FLAG;

type Handler = Box<dyn FnMut(&ShellAction) -> Result<ActionOutput, ActionFailure> + Send>;

struct Fake {
    calls: Mutex<Vec<ShellAction>>,
    handler: Mutex<Handler>,
}

impl Fake {
    fn ok() -> Self {
        Self::with(Box::new(|_| {
            Ok(ActionOutput {
                message: "done".into(),
                data: None,
            })
        }))
    }
    fn with(handler: Handler) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            handler: Mutex::new(handler),
        }
    }
    fn kinds(&self) -> Vec<ShellActionKind> {
        self.calls.lock().unwrap().iter().map(|a| a.kind).collect()
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl ShellExecutor for Fake {
    fn execute(&self, action: &ShellAction) -> Result<ActionOutput, ActionFailure> {
        self.calls.lock().unwrap().push(action.clone());
        (self.handler.lock().unwrap())(action)
    }
}

struct Harness {
    fake: Fake,
    gate: MutationGate,
    policy: Mutex<AutomationPolicy>,
    clock: Mutex<Instant>,
    audit: Mutex<Vec<String>>,
}

impl Harness {
    fn new(policy: AutomationPolicy) -> Self {
        Self::with_fake(Fake::ok(), policy)
    }
    fn with_fake(fake: Fake, policy: AutomationPolicy) -> Self {
        Self {
            fake,
            gate: MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW),
            policy: Mutex::new(policy),
            clock: Mutex::new(Instant::now()),
            audit: Mutex::new(Vec::new()),
        }
    }
    fn advance(&self, by: Duration) {
        *self.clock.lock().unwrap() += by;
    }
    fn set_policy(&self, policy: AutomationPolicy) {
        *self.policy.lock().unwrap() = policy;
    }
    fn run(&self, argv: &[&str]) -> Reply {
        self.run_with(false, argv)
    }
    fn run_with(&self, exiting: bool, argv: &[&str]) -> Reply {
        let policy = || *self.policy.lock().unwrap();
        let now = || *self.clock.lock().unwrap();
        let audit = |line: &str| self.audit.lock().unwrap().push(line.to_string());
        let env = ForwardEnv {
            executor: &self.fake,
            policy: &policy,
            gate: &self.gate,
            now: &now,
            audit: &audit,
        };
        handle_cli_argv_unless_exiting(
            exiting,
            &env,
            argv.iter().map(|value| value.to_string()).collect(),
        )
    }
    fn audit_lines(&self) -> Vec<String> {
        self.audit.lock().unwrap().clone()
    }
}

const OFF: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: false,
};
const ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: true,
    allow_voice_mutations: false,
};

const MUTATIONS: &[&[&str]] = &[
    &["quick-command", "run", "build"],
    &["quick-command", "stop", "build"],
    &["audio", "volume", "40"],
    &["audio", "mute", "on"],
    &["theme", "set", "base-dark"],
    &["window", "left"],
    &["speech", "toggle"],
    &["stack", "open", r"C:\Users"],
    &["voice"],
];

fn with_flag(verb: &[&str]) -> Vec<&'static str> {
    let mut argv: Vec<&'static str> = verb
        .iter()
        .map(|value| &*Box::leak(value.to_string().into_boxed_str()))
        .collect();
    argv.push(FLAG);
    argv
}

// ---------------------------------------------------------------- the mutation gate

#[test]
fn every_mutation_is_rejected_by_default_even_with_the_flag() {
    let harness = Harness::new(OFF);
    for verb in MUTATIONS {
        let reply = harness.run(&with_flag(verb));
        assert_eq!(
            reply.status,
            ReplyStatus::Rejected,
            "{verb:?}: {}",
            reply.message
        );
        assert_eq!(reply.code.as_deref(), Some("mutationsDisabled"), "{verb:?}");
        assert!(
            reply.message.to_ascii_lowercase().contains("settings"),
            "the message must tell the user where the switch is: {}",
            reply.message
        );
    }
    assert_eq!(harness.fake.count(), 0, "nothing may reach the executor");
}

#[test]
fn a_mutation_without_the_flag_is_rejected_even_when_the_setting_is_on() {
    let harness = Harness::new(ON);
    for verb in MUTATIONS {
        let reply = harness.run(verb);
        assert_eq!(reply.status, ReplyStatus::Rejected, "{verb:?}");
        assert!(
            reply.message.contains("explicitly enabled"),
            "{}",
            reply.message
        );
    }
    assert_eq!(harness.fake.count(), 0);
}

#[test]
fn flag_plus_setting_runs_each_mutation_once_through_the_executor() {
    let harness = Harness::new(ON);
    for verb in MUTATIONS {
        let reply = harness.run(&with_flag(verb));
        assert_eq!(
            reply.status,
            ReplyStatus::Accepted,
            "{verb:?}: {}",
            reply.message
        );
        assert_eq!(reply.code.as_deref(), Some("ok"));
        // Release the rate limit between verbs: this test is about authorization, not throttling.
        harness.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    }
    assert_eq!(harness.fake.count(), MUTATIONS.len());
    let first = harness.fake.calls.lock().unwrap()[0].clone();
    assert_eq!(first.kind, ShellActionKind::RunQuickCommand);
    assert_eq!(first.target.as_deref(), Some("build"));
}

#[test]
fn the_setting_is_read_for_every_request_so_turning_it_off_takes_effect_at_once() {
    let harness = Harness::new(ON);
    assert_eq!(
        harness.run(&with_flag(&["audio", "mute", "on"])).status,
        ReplyStatus::Accepted
    );
    harness.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    harness.set_policy(OFF);
    let reply = harness.run(&with_flag(&["audio", "mute", "off"]));
    assert_eq!(reply.status, ReplyStatus::Rejected);
    assert_eq!(harness.fake.count(), 1);
}

#[test]
fn the_voice_setting_never_unlocks_cli_mutations() {
    let harness = Harness::new(AutomationPolicy {
        allow_mutations: false,
        allow_voice_mutations: true,
    });
    let reply = harness.run(&with_flag(&["audio", "volume", "10"]));
    assert_eq!(reply.status, ReplyStatus::Rejected);
    assert_eq!(reply.code.as_deref(), Some("mutationsDisabled"));
}

#[test]
fn read_only_and_ui_verbs_need_only_the_flag_and_return_executor_data() {
    let fake = Fake::with(Box::new(|action| {
        Ok(ActionOutput {
            message: format!("ran {}", action.kind.wire_name()),
            data: Some(serde_json::json!([{"id": "build", "label": "Build"}])),
        })
    }));
    let harness = Harness::with_fake(fake, OFF);
    for verb in [
        &["status"][..],
        &["quick-commands", "list"],
        &["themes", "list"],
        &["providers"],
        &["search"],
        &["search", "query", "reports"],
        &["terminal"],
        &["settings"],
        &["snip"],
    ] {
        let reply = harness.run(&with_flag(verb));
        assert_eq!(
            reply.status,
            ReplyStatus::Accepted,
            "{verb:?}: {}",
            reply.message
        );
        assert!(reply.data.is_some(), "{verb:?} carries the executor data");
    }
    assert!(
        harness.audit_lines().is_empty(),
        "only mutations are audited"
    );
    // Without the flag nothing runs.
    let before = harness.fake.count();
    let reply = harness.run(&["status"]);
    assert_eq!(reply.status, ReplyStatus::Rejected);
    assert_eq!(harness.fake.count(), before);
}

#[test]
fn workspace_and_destructive_verbs_are_rejected_with_every_flag_and_every_setting() {
    let harness = Harness::new(AutomationPolicy {
        allow_mutations: true,
        allow_voice_mutations: true,
    });
    for argv in [
        &[FLAG, "workspace", "activate", "main"][..],
        &[FLAG, "--user-present", "workspace", "activate", "main"],
        &[
            FLAG,
            "--user-present",
            "--authenticated",
            "workspace",
            "delete",
            "main",
            "--confirm",
            "delete-workspace:main",
        ],
    ] {
        let reply = harness.run(argv);
        assert_eq!(reply.status, ReplyStatus::Rejected, "{argv:?}");
        assert!(
            reply
                .message
                .contains("not accepted over single-instance forwarding"),
            "{}",
            reply.message
        );
    }
    assert_eq!(harness.fake.count(), 0);
}

#[test]
fn malformed_unknown_and_oversize_requests_are_rejected_before_any_effect() {
    let harness = Harness::new(ON);
    let huge = "x".repeat(10_000);
    for argv in [
        vec![FLAG, "format-disk"],
        vec![FLAG, "quick-command", "run", "a;calc"],
        vec![FLAG, "quick-command", "run", "Not-A-Slug"],
        vec![FLAG, "audio", "volume", "101"],
        vec![FLAG, "audio", "volume", "-1"],
        vec![FLAG, "audio", "mute", "maybe"],
        vec![FLAG, "window", "close"],
        vec![FLAG, "theme", "set", "../x"],
        vec![FLAG, "stack", "open", r"\\server\share"],
        vec![FLAG, "stack", "open", "relative"],
        vec![FLAG, "--run", "cmd.exe"],
        vec![FLAG, "quick-command", "run", huge.as_str()],
        vec![FLAG, "quick-command", "run", "a", "b"],
        vec![FLAG],
    ] {
        let reply = harness.run(&argv);
        assert_eq!(reply.status, ReplyStatus::Rejected, "{:?}", argv.len());
        assert!(
            reply.message.chars().count() <= 300,
            "rejections must not echo oversize input"
        );
        assert!(!reply.message.contains(&huge));
    }
    assert_eq!(harness.fake.count(), 0);
    assert!(
        harness.audit_lines().is_empty(),
        "an unparsable request has no verb to audit"
    );
}

// ---------------------------------------------------------------- exit admission

#[test]
fn an_exiting_instance_answers_exiting_and_neither_runs_audits_nor_spends_the_rate_limit() {
    let harness = Harness::new(ON);
    for _ in 0..20 {
        let reply = harness.run_with(true, &with_flag(&["audio", "mute", "on"]));
        assert_eq!(reply.status, ReplyStatus::Exiting);
    }
    assert_eq!(harness.fake.count(), 0);
    assert!(harness.audit_lines().is_empty());
    // The limiter was not consumed: five mutations still pass once the instance is live again.
    for _ in 0..5 {
        let reply = harness.run(&with_flag(&["audio", "mute", "toggle"]));
        assert_eq!(reply.status, ReplyStatus::Accepted, "{}", reply.message);
    }
}

#[test]
fn an_executor_that_reports_exiting_maps_to_the_exiting_status() {
    let fake = Fake::with(Box::new(|_| {
        Err(ActionFailure::new(
            FailureCode::Exiting,
            "JasonShell is exiting",
        ))
    }));
    let harness = Harness::with_fake(fake, ON);
    let reply = harness.run(&with_flag(&["audio", "mute", "on"]));
    assert_eq!(reply.status, ReplyStatus::Exiting);
}

// ---------------------------------------------------------------- serialization and rate limit

#[test]
fn the_sixth_mutation_in_ten_seconds_is_rate_limited_and_the_window_slides() {
    let harness = Harness::new(ON);
    for _ in 0..5 {
        assert_eq!(
            harness.run(&with_flag(&["audio", "mute", "toggle"])).status,
            ReplyStatus::Accepted
        );
    }
    let sixth = harness.run(&with_flag(&["audio", "mute", "toggle"]));
    assert_eq!(sixth.status, ReplyStatus::Rejected);
    assert_eq!(sixth.code.as_deref(), Some("rateLimited"));
    assert!(sixth.message.to_ascii_lowercase().contains("retry"));
    assert_eq!(harness.fake.count(), 5);
    // UI navigation is not a mutation and is not throttled by it.
    assert_eq!(
        harness.run(&with_flag(&["search"])).status,
        ReplyStatus::Accepted
    );
    harness.advance(MUTATION_RATE_WINDOW + Duration::from_millis(1));
    assert_eq!(
        harness.run(&with_flag(&["audio", "mute", "toggle"])).status,
        ReplyStatus::Accepted
    );
}

#[test]
fn rejected_attempts_do_not_spend_the_rate_limit() {
    let harness = Harness::new(OFF);
    for _ in 0..50 {
        let reply = harness.run(&with_flag(&["audio", "mute", "on"]));
        assert_eq!(reply.code.as_deref(), Some("mutationsDisabled"));
    }
    harness.set_policy(ON);
    assert_eq!(
        harness.run(&with_flag(&["audio", "mute", "on"])).status,
        ReplyStatus::Accepted
    );
}

#[test]
fn a_mutation_in_flight_makes_the_next_one_busy_but_not_navigation() {
    let harness = Harness::new(ON);
    let held = harness
        .gate
        .admit(
            crate::shell_action::Invoker::Cli,
            *harness.clock.lock().unwrap(),
        )
        .unwrap();
    let busy = harness.run(&with_flag(&["quick-command", "run", "build"]));
    assert_eq!(busy.status, ReplyStatus::Rejected);
    assert_eq!(busy.code.as_deref(), Some("busy"));
    assert_eq!(
        harness.run(&with_flag(&["terminal"])).status,
        ReplyStatus::Accepted
    );
    drop(held);
    assert_eq!(
        harness
            .run(&with_flag(&["quick-command", "run", "build"]))
            .status,
        ReplyStatus::Accepted
    );
}

#[test]
fn the_permit_is_released_after_a_failed_mutation() {
    let fake = Fake::with(Box::new(|_| {
        Err(ActionFailure::new(
            FailureCode::Failed,
            "audio is unavailable",
        ))
    }));
    let harness = Harness::with_fake(fake, ON);
    for _ in 0..3 {
        let reply = harness.run(&with_flag(&["audio", "volume", "10"]));
        assert_eq!(reply.status, ReplyStatus::Error);
        assert_eq!(reply.code.as_deref(), Some("failed"));
    }
}

// ---------------------------------------------------------------- stale ids and executor outcomes

#[test]
fn a_stale_quick_command_id_is_a_rejection_not_a_crash_and_does_not_leak_other_ids() {
    let fake = Fake::with(Box::new(|action| {
        Err(ActionFailure::new(
            FailureCode::NotFound,
            format!(
                "no quick command with that id ({})",
                action.target.as_deref().unwrap_or("")
            ),
        ))
    }));
    let harness = Harness::with_fake(fake, ON);
    for verb in [
        &["quick-command", "run", "deleted-long-ago"][..],
        &["quick-command", "stop", "deleted-long-ago"],
        &["theme", "set", "removed-theme"],
    ] {
        let reply = harness.run(&with_flag(verb));
        assert_eq!(reply.status, ReplyStatus::Rejected, "{verb:?}");
        assert_eq!(reply.code.as_deref(), Some("notFound"));
    }
}

#[test]
fn invalid_target_failures_from_the_executor_are_rejections() {
    let fake = Fake::with(Box::new(|_| {
        Err(ActionFailure::new(
            FailureCode::InvalidTarget,
            "that path is not an existing directory",
        ))
    }));
    let harness = Harness::with_fake(fake, ON);
    let reply = harness.run(&with_flag(&["stack", "open", r"C:\does\not\exist"]));
    assert_eq!(reply.status, ReplyStatus::Rejected);
    assert_eq!(reply.code.as_deref(), Some("invalidTarget"));
}

#[test]
fn runtime_input_quick_commands_report_that_the_panel_opened() {
    let fake = Fake::with(Box::new(|_| {
        Ok(ActionOutput {
            message: "opened the Quick Commands panel; this command needs input".into(),
            data: Some(serde_json::json!({"panelOpened": true})),
        })
    }));
    let harness = Harness::with_fake(fake, ON);
    let reply = harness.run(&with_flag(&["quick-command", "run", "needs-input"]));
    assert_eq!(reply.status, ReplyStatus::Accepted);
    assert_eq!(reply.data.unwrap()["panelOpened"], true);
}

// ---------------------------------------------------------------- audit rule

#[test]
fn mutations_are_audited_with_verb_and_outcome_but_never_arguments() {
    let harness = Harness::new(OFF);
    harness.run(&with_flag(&["quick-command", "run", "payroll-secret-id"]));
    harness.set_policy(ON);
    harness.run(&with_flag(&["quick-command", "run", "payroll-secret-id"]));
    harness.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    harness.run(&with_flag(&["stack", "open", r"C:\Users\private-folder"]));
    let lines = harness.audit_lines();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].contains("runQuickCommand") && lines[0].contains("mutationsDisabled"));
    assert!(lines[1].contains("runQuickCommand") && lines[1].contains("accepted"));
    assert!(lines[2].contains("openStack"));
    for line in &lines {
        assert!(!line.contains("payroll-secret-id"), "{line}");
        assert!(!line.contains("private-folder"), "{line}");
    }
}

// ---------------------------------------------------------------- client rendering

fn reply(status: ReplyStatus, message: &str) -> Reply {
    Reply::new(status, message)
}

#[test]
fn json_output_is_one_line_with_a_fixed_envelope() {
    let accepted = reply(ReplyStatus::Accepted, "done")
        .with_code("ok")
        .with_data(serde_json::json!({"version": "1"}));
    let text = render_client_output(&accepted, true);
    assert!(!text.trim_end().contains('\n'), "{text}");
    let json: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(json["v"], 1);
    assert_eq!(json["ok"], true);
    assert_eq!(json["status"], "accepted");
    assert_eq!(json["code"], "ok");
    assert_eq!(json["message"], "done");
    assert_eq!(json["data"]["version"], "1");

    let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["code", "data", "message", "ok", "status", "v"]);
}

#[test]
fn json_errors_are_json_too_and_ok_is_false_for_every_non_accepted_status() {
    for (status, name) in [
        (ReplyStatus::Rejected, "rejected"),
        (ReplyStatus::Error, "error"),
        (ReplyStatus::Exiting, "exiting"),
    ] {
        let text = render_client_output(&reply(status, "nope").with_code("x"), true);
        let json: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(json["status"], name);
        assert!(json["data"].is_null() || json.get("data").is_none());
    }
}

#[test]
fn json_escapes_control_characters_in_messages() {
    let text = render_client_output(&reply(ReplyStatus::Rejected, "a\nb\u{1b}[31m"), true);
    assert!(!text.trim_end().contains('\n'));
    assert!(!text.contains('\u{1b}'));
    serde_json::from_str::<serde_json::Value>(text.trim()).unwrap();
}

#[test]
fn human_output_is_the_message_and_never_ansi() {
    let text = render_client_output(&reply(ReplyStatus::Accepted, "search toggled"), false);
    assert!(text.contains("search toggled"));
    assert!(!text.contains('\u{1b}'));
    let with_data = render_client_output(
        &reply(ReplyStatus::Accepted, "2 quick commands")
            .with_data(serde_json::json!([{"id": "a", "label": "A"}])),
        false,
    );
    assert!(with_data.contains("2 quick commands"));
    assert!(
        with_data.contains("\"id\""),
        "data is printed compactly: {with_data}"
    );
}

#[test]
fn wants_json_only_for_the_exact_flag() {
    let argv = |values: &[&str]| -> Vec<String> { values.iter().map(|v| v.to_string()).collect() };
    assert!(wants_json(&argv(&[FLAG, "--json", "status"])));
    assert!(wants_json(&argv(&["status", "--json"])));
    assert!(!wants_json(&argv(&["status", FLAG])));
    assert!(!wants_json(&argv(&[
        "status", "--JSON", "--json=1", "-json"
    ])));
}

// ---------------------------------------------------------------- wire compatibility

#[test]
fn the_reply_stays_wire_compatible_across_an_upgrade() {
    // Old server -> new client: no code, no data.
    let old: Reply = serde_json::from_str(r#"{"v":1,"status":"accepted","message":"ok"}"#).unwrap();
    assert!(old.code.is_none() && old.data.is_none());
    // New server -> new client round trip.
    let new = reply(ReplyStatus::Accepted, "ok")
        .with_code("ok")
        .with_data(serde_json::json!({"a": 1}));
    let wire = serde_json::to_string(&new).unwrap();
    assert_eq!(serde_json::from_str::<Reply>(&wire).unwrap(), new);
    // A reply without extras does not grow keys an old client would reject.
    let plain = serde_json::to_value(reply(ReplyStatus::Accepted, "ok")).unwrap();
    assert_eq!(plain.as_object().unwrap().len(), 3, "{plain}");
    // Unknown fields stay rejected.
    assert!(serde_json::from_str::<Reply>(
        r#"{"v":1,"status":"accepted","message":"ok","extra":1}"#
    )
    .is_err());
}

#[test]
fn the_help_text_documents_the_gate_and_every_new_verb() {
    for verb in [
        "status",
        "quick-commands list",
        "themes list",
        "quick-command run",
        "quick-command stop",
        "audio volume",
        "audio mute",
        "theme set",
        "window <",
        "speech toggle",
        "stack open",
        "search query",
        "voice",
        "--json",
        "Allow automation",
    ] {
        assert!(HELP_TEXT.contains(verb), "HELP_TEXT lacks {verb:?}");
    }
    assert!(HELP_TEXT.contains("Exit codes: 0 accepted, 2 rejected, 3 error or timeout, 4"));
}
